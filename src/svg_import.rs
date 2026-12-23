use std::collections::{HashMap, HashSet};

use roxmltree::{Node, ParsingOptions};

use super::{
    Blend, BoardPatch, Document, FillRule, Group, Layer, Matrix, Shape, valid_dimension,
    valid_layer_id,
};

use crate::stroke_style::{Cap, Join, StrokeScaling, StrokeStyle, normalize_dashes};
use transform::{Transform, parse_transform};

mod appearance;
mod clipping;
mod gradient;
pub(crate) mod path;
mod transform;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_NODES: u32 = 20_000;
const MAX_DEPTH: usize = 64;

impl Document {
    /// Imports supported SVG geometry as editable layers in SVG paint order.
    pub fn from_svg(source: &str) -> Result<Self, String> {
        Self::from_svg_profile(source, false).map(|(document, _)| document)
    }

    pub(crate) fn from_stencil_svg(source: &str) -> Result<(Self, [f64; 2]), String> {
        Self::from_svg_profile(source, true)
    }

    fn from_svg_profile(source: &str, physical: bool) -> Result<(Self, [f64; 2]), String> {
        let mode = if physical {
            ImportMode::Stencil
        } else {
            ImportMode::Artwork
        };
        if source.len() > MAX_BYTES {
            return Err(format!("SVG exceeds the {MAX_BYTES} byte input limit"));
        }
        let xml = roxmltree::Document::parse_with_options(
            source,
            ParsingOptions {
                allow_dtd: false,
                nodes_limit: MAX_NODES,
                ..ParsingOptions::default()
            },
        )
        .map_err(|error| format!("invalid SVG XML: {error}"))?;
        for node in xml.descendants() {
            if node.is_pi() {
                return Err("SVG processing instructions are unsupported".into());
            }
        }
        let root = xml.root_element();
        let namespace = root.tag_name().namespace();
        if root.tag_name().name() != "svg" || !matches!(namespace, Some(SVG_NS) | None) {
            return Err("expected an <svg> root element".into());
        }
        if mode == ImportMode::Stencil {
            validate_stencil_annotations(root)?;
        }
        let view_box = root.attribute("viewBox").map(parse_view_box).transpose()?;
        let width = dimension(root, "width", view_box.map(|view| view[2]), physical)?;
        let height = dimension(root, "height", view_box.map(|view| view[3]), physical)?;
        let (transform, origin) = viewport_transform(root, view_box, width, height, physical)?;
        // Physical artwork can be smaller than one CSS pixel. The temporary
        // Draw document uses its usual one-pixel minimum while the transform
        // and the returned viewport retain the exact physical size.
        let mut document = Self::new_sized(width.max(1.0), height.max(1.0))?;
        if let Some([x, y]) = origin {
            document.set_board(
                "main",
                BoardPatch {
                    name: None,
                    x: Some(x),
                    y: Some(y),
                    width: None,
                    height: None,
                    locked: None,
                },
            )?;
        }
        let mut explicit_ids = HashMap::new();
        for id in xml.descendants().filter_map(|node| node.attribute("id")) {
            *explicit_ids.entry(id).or_default() += 1;
        }
        let definitions = clipping::Definitions::collect(root, (width, height), &explicit_ids)?;
        let gradient_viewport = view_box.map_or((width, height), |view| (view[2], view[3]));
        let gradients = gradient::Gradients::collect(root, gradient_viewport, &explicit_ids)?;
        let mut appearance =
            appearance::Appearance::collect(root, &explicit_ids, gradient_viewport)?;
        document.patterns = std::mem::take(&mut appearance.tiles);
        let mut importer = Importer {
            namespace,
            mode,
            document: &mut document,
            ids: HashSet::new(),
            explicit_ids,
            definitions,
            gradients,
            appearance,
            next_id: 1,
        };
        validate_attributes(root, "svg", mode)?;
        let paint = Paint::for_node(root, &Paint::default())?;
        if paint.opacity != 1.0 {
            return Err("opacity on the SVG viewport is unsupported".into());
        }
        if paint.blend != Blend::Normal {
            return Err("blend modes on the SVG viewport are unsupported".into());
        }
        for child in importer.visit_children(root, paint)? {
            importer.finish(child, transform)?;
        }
        document.validate()?;
        Ok((document, [width, height]))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImportMode {
    Artwork,
    Clip,
    Stencil,
}

const CUT_ANNOTATIONS: [&str; 3] = ["data-layer", "data-kind", "data-operation"];

fn validate_stencil_annotations(root: Node<'_, '_>) -> Result<(), String> {
    for node in root.descendants().filter(Node::is_element) {
        for attribute in node.attributes() {
            let name = attribute.name();
            if name.starts_with("on") || name == "href" {
                return at_element(node, || {
                    Err(format!("unsupported Stencil SVG attribute {name:?}"))
                });
            }
            if CUT_ANNOTATIONS.contains(&name) && attribute.value() != "cut" {
                return at_element(node, || {
                    Err(format!(
                        "Stencil SVG {name} marks a non-cut operation; supply artwork containing cut geometry only"
                    ))
                });
            }
        }
    }
    Ok(())
}

struct Importer<'a, 'input> {
    namespace: Option<&'input str>,
    mode: ImportMode,
    document: &'a mut Document,
    ids: HashSet<String>,
    explicit_ids: HashMap<&'input str, usize>,
    definitions: clipping::Definitions,
    gradients: gradient::Gradients,
    appearance: appearance::Appearance,
    next_id: usize,
}

enum Target {
    Layer(usize),
    Group(usize),
}

struct Imported {
    target: Target,
    transform: Transform,
}

// Imported layers and groups are finished in postorder. Keep pending group
// state in a bounded heap stack so nested SVG cannot multiply visitor frames.
struct VisitFrame<'a, 'input> {
    paint: Paint,
    fallback_id: Option<&'a str>,
    remaining: std::vec::IntoIter<Node<'a, 'input>>,
    imported: Vec<Imported>,
    group: Option<PendingGroup<'a, 'input>>,
}

struct PendingGroup<'a, 'input> {
    node: Node<'a, 'input>,
    fallback_id: Option<&'a str>,
    name: Option<String>,
    blend: Blend,
    opacity: f64,
    displayed: bool,
    presentation_matters: bool,
    transform: Transform,
    has_mask_paint: bool,
    mask_id: Option<String>,
    filter: Option<Vec<crate::draw_appearance::effects::LiveEffect>>,
}

fn at_element<T>(
    node: Node<'_, '_>,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    work().map_err(|error| {
        if error.starts_with("at <") {
            return error;
        }
        let tag = node.tag_name().name();
        let row = node.document().text_pos_at(node.range().start).row;
        format!("at <{tag}> on line {row}: {error}")
    })
}

impl Importer<'_, '_> {
    fn visit_children(
        &mut self,
        root: Node<'_, '_>,
        paint: Paint,
    ) -> Result<Vec<Imported>, String> {
        self.validate_child_metadata(root)?;
        let mut frames = vec![VisitFrame {
            paint,
            fallback_id: None,
            remaining: graphics(root).collect::<Vec<_>>().into_iter(),
            imported: Vec::new(),
            group: None,
        }];
        loop {
            let depth = frames.len();
            let frame = frames.last_mut().expect("root visit frame");
            if let Some(node) = frame.remaining.next() {
                if depth > MAX_DEPTH {
                    return at_element(node, || {
                        Err(format!(
                            "SVG nesting exceeds the depth limit of {MAX_DEPTH}"
                        ))
                    });
                }
                let tag = node.tag_name().name();
                let paint = at_element(node, || {
                    if !is_shape(tag) && tag != "g" {
                        return Err(format!("unsupported SVG element <{tag}>"));
                    }
                    Paint::for_node(node, &frame.paint)
                })?;
                if tag == "g" {
                    let nested = at_element(node, || {
                        validate_attributes(node, tag, self.mode)?;
                        self.begin_group(node, paint, frame.fallback_id)
                    })?;
                    frames.push(nested);
                } else {
                    let item =
                        at_element(node, || self.visit_shape(node, paint, frame.fallback_id))?;
                    frame.imported.push(item);
                }
            } else {
                let frame = frames.pop().expect("completed visit frame");
                let Some(group) = frame.group else {
                    return Ok(frame.imported);
                };
                if let Some(item) =
                    at_element(group.node, || self.finish_group(group, frame.imported))?
                {
                    frames
                        .last_mut()
                        .expect("group parent visit frame")
                        .imported
                        .push(item);
                }
            }
        }
    }

    fn validate_child_metadata(&self, node: Node<'_, '_>) -> Result<(), String> {
        for child in element_children(node) {
            let tag = child.tag_name().name();
            if child.tag_name().namespace() != self.namespace {
                return at_element(child, || Err("foreign XML elements are unsupported".into()));
            }
            if matches!(tag, "title" | "desc") && element_children(child).next().is_some() {
                return at_element(child, || {
                    Err("embedded markup in SVG descriptions is unsupported".into())
                });
            }
        }
        Ok(())
    }

    fn visit_shape(
        &mut self,
        node: Node<'_, '_>,
        mut paint: Paint,
        fallback_id: Option<&str>,
    ) -> Result<Imported, String> {
        if self.mode == ImportMode::Stencil
            && paint.fill == "none"
            && !paint.authored_fill_rule
            && node.ancestors().any(|ancestor| {
                CUT_ANNOTATIONS
                    .iter()
                    .any(|name| ancestor.attribute(*name) == Some("cut"))
            })
        {
            // Marked stroke-only contours describe boundaries, not painted regions.
            paint.fill_rule = FillRule::Evenodd;
        }
        let id = self.id(node.attribute("id"), fallback_id);
        let viewport = (self.document.width, self.document.height);
        let binding = self.appearance.pattern(&paint.fill);
        let paint = if binding.is_some() {
            Paint {
                fill: "none".into(),
                ..paint
            }
        } else {
            paint
        };
        let (mut layer, transform) = load_shape(
            node,
            id,
            &paint,
            viewport,
            self.mode,
            self.gradients.paint(&paint.fill)?,
        )?;
        layer.pattern = binding;
        let target = Target::Layer(self.document.layers.len());
        self.document.layers.push(layer);
        Ok(Imported { target, transform })
    }

    fn begin_group<'a, 'input>(
        &mut self,
        group: Node<'a, 'input>,
        paint: Paint,
        fallback_id: Option<&'a str>,
    ) -> Result<VisitFrame<'a, 'input>, String> {
        let name = group
            .attribute("data-name")
            .map(super::presentation::parse_name)
            .transpose()?
            .flatten();
        let blend = if paint.blend == Blend::Normal && !paint.isolated {
            Blend::PassThrough
        } else {
            paint.blend
        };
        let presentation_matters = name.is_some()
            || blend != Blend::PassThrough
            || paint.opacity != 1.0
            || !paint.displayed;
        // display:none is represented on this group rather than inherited into descendants.
        let child_paint = Paint {
            displayed: true,
            ..paint.clone()
        };
        let filter = self.appearance.filter(group)?;
        let transform = group
            .attribute("transform")
            .map(parse_transform)
            .transpose()?
            .unwrap_or(Transform::IDENTITY);
        let original_children: Vec<_> = graphics(group).collect();
        let direct_clip = clipping::reference(group)?;
        let native_paint = if direct_clip.is_none() {
            clipping::native_pattern(
                &original_children,
                &child_paint,
                &self.definitions,
                &self.explicit_ids,
                &mut self.gradients,
            )?
        } else {
            None
        };
        let (content, clip, mask_paint) = if let Some(repaint) = native_paint {
            self.validate_child_metadata(group)?;
            (repaint.content, Some(repaint.clip), Some(repaint.paint))
        } else {
            (group, direct_clip, None)
        };
        if clip.is_some() && !paint.visible {
            return Err("clipping with inherited hidden visibility is unsupported".into());
        }
        let has_mask_paint = mask_paint.is_some();
        let mask_id = if let Some(clip) = clip {
            let mut mask = self.definitions.instantiate(clip, mask_paint)?;
            mask.id = self.id(Some(&mask.id), None);
            mask.visible &= paint.visible;
            let id = mask.id.clone();
            self.document.layers.push(mask);
            Some(id)
        } else {
            None
        };
        let preferred = group
            .attribute("id")
            .filter(|id| valid_layer_id(id))
            .or(fallback_id);
        let child_fallback =
            if mask_id.is_none() && original_children.len() == 1 && !presentation_matters {
                preferred
            } else {
                None
            };
        self.validate_child_metadata(content)?;
        let remaining = if content == group {
            original_children
        } else {
            graphics(content).collect()
        };
        Ok(VisitFrame {
            paint: child_paint,
            fallback_id: child_fallback,
            remaining: remaining.into_iter(),
            imported: Vec::new(),
            group: Some(PendingGroup {
                node: group,
                fallback_id,
                name,
                blend,
                opacity: paint.opacity,
                displayed: paint.displayed,
                presentation_matters,
                transform,
                has_mask_paint,
                mask_id,
                filter,
            }),
        })
    }

    fn finish_group(
        &mut self,
        pending: PendingGroup<'_, '_>,
        mut children: Vec<Imported>,
    ) -> Result<Option<Imported>, String> {
        let PendingGroup {
            node: group,
            fallback_id,
            name,
            blend,
            opacity,
            displayed,
            presentation_matters,
            transform,
            has_mask_paint,
            mask_id,
            filter,
        } = pending;
        if children.is_empty() && !has_mask_paint {
            if mask_id.is_some() {
                return Err("SVG clip requires at least one supported content node".into());
            }
            if presentation_matters {
                return Err("SVG group presentation requires a supported content node".into());
            }
            return Ok(None);
        }
        if let Some(filter) = filter {
            let [child] = children.as_mut_slice() else {
                return Err("editable SVG filters require a wrapper around one object".into());
            };
            let (effects, child_blend) = match child.target {
                Target::Layer(index) => {
                    let layer = &mut self.document.layers[index];
                    (&mut layer.effects, &layer.blend)
                }
                Target::Group(index) => {
                    let group = &mut self.document.groups[index];
                    (&mut group.effects, &group.blend)
                }
            };
            // The wrapper repeats the blend mode of its object.
            if mask_id.is_some()
                || name.is_some()
                || opacity != 1.0
                || !displayed
                || blend != Blend::PassThrough && blend != *child_blend
                || transform.matrix != Matrix::IDENTITY
            {
                return Err("editable SVG filters require a plain wrapper".into());
            }
            if !effects.is_empty() {
                return Err("nested SVG filters cannot remain editable".into());
            }
            *effects = filter;
            return Ok(children.pop());
        }
        let preserve_filter_coordinates = transform.matrix != Matrix::IDENTITY
            && children.first().is_some_and(|child| match child.target {
                Target::Layer(index) => !self.document.layers[index].effects.is_empty(),
                Target::Group(index) => !self.document.groups[index].effects.is_empty(),
            });
        if children.len() == 1
            && mask_id.is_none()
            && !presentation_matters
            && !preserve_filter_coordinates
        {
            let child = &mut children[0];
            child.transform = transform.compose(child.transform)?;
            return Ok(children.pop());
        }
        let id = self.id(group.attribute("id"), fallback_id);
        let mut members = mask_id.clone().into_iter().collect::<Vec<_>>();
        for child in children {
            members.push(self.finish(child, Transform::IDENTITY)?);
        }
        let target = Target::Group(self.document.groups.len());
        self.document.groups.push(Group {
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
            object_blend: None,
            id,
            members,
            transform: Matrix::IDENTITY,
            clip: mask_id,
            frame: None,
            frame_items: Default::default(),
            name,
            blend,
            opacity,
            visible: displayed,
        });
        Ok(Some(Imported { target, transform }))
    }

    fn finish(&mut self, item: Imported, outer: Transform) -> Result<String, String> {
        let mut transform = outer.compose(item.transform)?;
        match item.target {
            Target::Layer(index) => {
                let layer = &mut self.document.layers[index];
                if layer.pattern.is_some()
                    || !layer.effects.is_empty()
                    || !matches!(layer.kind, Shape::Path)
                        && layer
                            .gradient
                            .as_ref()
                            .is_some_and(crate::gradient::Gradient::uses_user_space)
                {
                    transform.preserve_matrix();
                }
                transform.apply_to_layer(layer)?;
                Ok(layer.id.clone())
            }
            Target::Group(index) => {
                let group = &mut self.document.groups[index];
                group.transform = transform.matrix;
                Ok(group.id.clone())
            }
        }
    }

    fn id(&mut self, explicit: Option<&str>, fallback: Option<&str>) -> String {
        if let Some(id) = explicit.or(fallback).filter(|id| valid_layer_id(id))
            && self.ids.insert(id.to_owned())
        {
            return id.to_owned();
        }
        loop {
            let generated = format!("layer-{}", self.next_id);
            self.next_id += 1;
            if !self.explicit_ids.contains_key(generated.as_str())
                && self.ids.insert(generated.clone())
            {
                return generated;
            }
        }
    }
}

fn element_children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn graphics<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    element_children(node)
        .filter(|child| !matches!(child.tag_name().name(), "title" | "desc" | "defs"))
}

fn is_shape(tag: &str) -> bool {
    matches!(
        tag,
        "rect" | "circle" | "ellipse" | "path" | "line" | "polyline" | "polygon"
    )
}

fn load_shape(
    node: Node<'_, '_>,
    id: String,
    paint: &Paint,
    viewport: (f64, f64),
    mode: ImportMode,
    gradient: Option<crate::gradient::Gradient>,
) -> Result<(Layer, Transform), String> {
    let tag = node.tag_name().name();
    validate_attributes(node, tag, mode)?;
    for child in element_children(node) {
        if child.tag_name().namespace() != node.tag_name().namespace()
            || !matches!(child.tag_name().name(), "title" | "desc")
            || element_children(child).next().is_some()
        {
            return Err("nested graphics or animation inside a shape are unsupported".into());
        }
    }
    let mut layer = to_layer(node, id, paint, viewport, gradient)?;
    let transform = if let Some(value) = node.attribute("transform") {
        if matches!(layer.kind, Shape::Path) {
            let (outer, local) = transform::split_path_transform(value)?;
            local.apply_to_layer(&mut layer)?;
            outer
        } else {
            parse_transform(value)?
        }
    } else {
        Transform::IDENTITY
    };
    layer.validate()?;
    Ok((layer, transform))
}

fn validate_attributes(node: Node<'_, '_>, tag: &str, mode: ImportMode) -> Result<(), String> {
    let geometry = match tag {
        "svg" => &[
            "width",
            "height",
            "viewBox",
            "preserveAspectRatio",
            "version",
        ][..],
        "g" => &["clip-path", "filter"],
        "rect" => &["x", "y", "width", "height", "rx", "ry"],
        "circle" => &["cx", "cy", "r"],
        "ellipse" => &["cx", "cy", "rx", "ry"],
        "path" => &["d"],
        "line" => &["x1", "y1", "x2", "y2"],
        "polyline" | "polygon" => &["points"],
        _ => unreachable!(),
    };
    for attribute in node.attributes() {
        let name = attribute.name();
        if attribute.namespace().is_some()
            || !(geometry.contains(&name)
                || PRESENTATION.contains(&name)
                || matches!(name, "id" | "style")
                || (name == "clip-rule" && mode == ImportMode::Clip)
                || (name == "class" && mode == ImportMode::Stencil)
                || (name == "transform" && tag != "svg")
                || name.starts_with("data-"))
        {
            return Err(format!("unsupported SVG attribute {name:?}"));
        }
    }
    Ok(())
}

fn finite_number(value: &str) -> Result<f64, String> {
    // Unlike Rust floats, SVG numbers cannot contain non-finite values.
    match value.parse::<f64>() {
        Ok(number) if number.is_finite() => Ok(number),
        _ => Err(format!("expected a finite SVG number, got {value:?}")),
    }
}

fn length(value: &str) -> Result<f64, String> {
    let value = value.trim();
    finite_number(value.strip_suffix("px").unwrap_or(value))
}

fn numbers(value: &str) -> Result<Vec<f64>, String> {
    let mut result = Vec::new();
    for part in value.split(',') {
        let mut words = part.split_ascii_whitespace().peekable();
        if words.peek().is_none() {
            return Err("empty value in SVG number list".into());
        }
        for word in words {
            result.push(finite_number(word)?);
            if result.len() > 6 {
                return Err("too many values in SVG number list".into());
            }
        }
    }
    Ok(result)
}

fn parse_view_box(value: &str) -> Result<[f64; 4], String> {
    let view: [f64; 4] = numbers(value)?
        .try_into()
        .map_err(|_| "viewBox requires four numbers")?;
    if view[2] <= 0.0 || view[3] <= 0.0 {
        return Err("viewBox dimensions must be positive".into());
    }
    Ok(view)
}

fn dimension(
    node: Node<'_, '_>,
    key: &str,
    fallback: Option<f64>,
    physical: bool,
) -> Result<f64, String> {
    let parse = if physical { physical_length } else { length };
    let value = node.attribute(key).map(parse).transpose()?.or(fallback);
    value
        .filter(|&value| {
            if physical {
                value > 0.0 && value <= f64::from(u32::MAX)
            } else {
                valid_dimension(value)
            }
        })
        .ok_or_else(|| {
            if physical {
                format!(
                    "SVG {key} must be positive and at most {} CSS pixels",
                    u32::MAX
                )
            } else {
                format!("SVG {key} must be between 1 and {} pixels", u32::MAX)
            }
        })
}

fn physical_length(value: &str) -> Result<f64, String> {
    let value = value.trim();
    for (unit, scale) in [
        ("mm", 96.0 / 25.4),
        ("cm", 96.0 / 2.54),
        ("in", 96.0),
        ("pt", 96.0 / 72.0),
        ("pc", 16.0),
        ("Q", 96.0 / 101.6),
        ("q", 96.0 / 101.6),
    ] {
        if let Some(number) = value.strip_suffix(unit) {
            return finite_number(number).map(|number| number * scale);
        }
    }
    length(value)
}

fn viewport_transform(
    node: Node<'_, '_>,
    view_box: Option<[f64; 4]>,
    width: f64,
    height: f64,
    physical: bool,
) -> Result<(Transform, Option<[f64; 2]>), String> {
    let aspect = node.attribute("preserveAspectRatio").map(str::trim);
    if physical {
        return physical_viewport_transform(aspect, view_box, width, height)
            .map(|transform| (transform, None));
    }
    if !matches!(aspect, None | Some("none" | "xMidYMid" | "xMidYMid meet")) {
        return Err("unsupported SVG preserveAspectRatio value".into());
    }
    let Some([min_x, min_y, view_width, view_height]) = view_box else {
        return Ok((Transform::IDENTITY, None));
    };
    if width == view_width && height == view_height {
        let origin = (min_x != 0.0 || min_y != 0.0).then_some([min_x, min_y]);
        return Ok((Transform::IDENTITY, origin));
    }
    let (sx, sy) = (width / view_width, height / view_height);
    let (sx, sy, inset_x, inset_y) = if aspect == Some("none") || sx == sy {
        (sx, sy, 0.0, 0.0)
    } else {
        let scale = sx.min(sy);
        (
            scale,
            scale,
            (width - scale * view_width) / 2.0,
            (height - scale * view_height) / 2.0,
        )
    };
    Transform::new(
        [sx, 0.0, 0.0, sy, inset_x - min_x * sx, inset_y - min_y * sy],
        false,
    )
    .map(|transform| (transform, None))
}

fn physical_viewport_transform(
    aspect: Option<&str>,
    view_box: Option<[f64; 4]>,
    width: f64,
    height: f64,
) -> Result<Transform, String> {
    let mut tokens = aspect.unwrap_or("xMidYMid meet").split_ascii_whitespace();
    let align = tokens.next().ok_or("empty SVG preserveAspectRatio")?;
    let method = tokens.next().unwrap_or("meet");
    if tokens.next().is_some() || !matches!(method, "meet" | "slice") {
        return Err("unsupported SVG preserveAspectRatio value".into());
    }
    let factors = match align {
        "none" => None,
        "xMinYMin" => Some((0.0, 0.0)),
        "xMidYMin" => Some((0.5, 0.0)),
        "xMaxYMin" => Some((1.0, 0.0)),
        "xMinYMid" => Some((0.0, 0.5)),
        "xMidYMid" => Some((0.5, 0.5)),
        "xMaxYMid" => Some((1.0, 0.5)),
        "xMinYMax" => Some((0.0, 1.0)),
        "xMidYMax" => Some((0.5, 1.0)),
        "xMaxYMax" => Some((1.0, 1.0)),
        _ => return Err("unsupported SVG preserveAspectRatio alignment".into()),
    };
    let Some([x, y, w, h]) = view_box else {
        return Ok(Transform::IDENTITY);
    };
    let (sx, sy) = (width / w, height / h);
    let (sx, sy, inset_x, inset_y) = if let Some((ax, ay)) = factors {
        let scale = if method == "slice" {
            sx.max(sy)
        } else {
            sx.min(sy)
        };
        (
            scale,
            scale,
            (width - w * scale) * ax,
            (height - h * scale) * ay,
        )
    } else {
        (sx, sy, 0.0, 0.0)
    };
    Transform::new(
        [sx, 0.0, 0.0, sy, inset_x - x * sx, inset_y - y * sy],
        false,
    )
}

const PRESENTATION: [&str; 15] = [
    "fill",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "vector-effect",
    "opacity",
    "visibility",
    "display",
    "mix-blend-mode",
    "isolation",
];

#[derive(Clone)]
struct Paint {
    fill: String,
    fill_rule: FillRule,
    authored_fill_rule: bool,
    stroke: String,
    stroke_width: f64,
    stroke_style: StrokeStyle,
    opacity: f64,
    visible: bool,
    displayed: bool,
    blend: Blend,
    isolated: bool,
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            fill: super::default_fill(),
            fill_rule: FillRule::default(),
            authored_fill_rule: false,
            stroke: super::default_stroke(),
            stroke_width: super::default_stroke_width(),
            stroke_style: StrokeStyle::default(),
            opacity: 1.0,
            visible: true,
            displayed: true,
            blend: Blend::Normal,
            isolated: false,
        }
    }
}

const STROKE_SCALE_ATTRIBUTE: &str = "data-liris-stroke-scale";

fn parse_vector_effect(
    value: Option<&str>,
    inherited: StrokeScaling,
) -> Result<StrokeScaling, String> {
    match value.map(str::trim) {
        None | Some("none") => Ok(StrokeScaling::Transform),
        Some("inherit") => Ok(match inherited {
            StrokeScaling::Uniform => StrokeScaling::Fixed,
            scaling => scaling,
        }),
        Some("non-scaling-stroke") => Ok(StrokeScaling::Fixed),
        Some(value) => Err(format!("unsupported SVG vector-effect {value:?}")),
    }
}

impl Paint {
    fn for_node(node: Node<'_, '_>, parent: &Self) -> Result<Self, String> {
        let mut values = PRESENTATION.map(|name| node.attribute(name));
        if let Some(style) = node.attribute("style") {
            for declaration in style
                .split(';')
                .map(str::trim)
                .filter(|part| !part.is_empty())
            {
                let (name, value) = declaration
                    .split_once(':')
                    .ok_or("invalid SVG style declaration")?;
                let index = PRESENTATION
                    .iter()
                    .position(|property| *property == name.trim())
                    .ok_or_else(|| format!("unsupported SVG style property {:?}", name.trim()))?;
                values[index] = Some(value);
            }
        }
        let [
            fill,
            fill_rule,
            stroke,
            stroke_width,
            cap,
            join,
            miter_limit,
            dashes,
            dash_offset,
            vector_effect,
            opacity,
            visibility,
            display,
            blend,
            isolation,
        ] = values.map(|value| value.map(str::trim));
        let mut paint = Self {
            fill: match fill {
                None | Some("inherit") => parent.fill.clone(),
                Some(value) => gradient::paint_value(value)?,
            },
            fill_rule: match fill_rule {
                None | Some("inherit") => parent.fill_rule,
                Some("nonzero") => FillRule::Nonzero,
                Some("evenodd") => FillRule::Evenodd,
                Some(value) => return Err(format!("unsupported SVG fill-rule {value:?}")),
            },
            authored_fill_rule: parent.authored_fill_rule
                || matches!(fill_rule, Some("nonzero" | "evenodd")),
            stroke: match stroke {
                None | Some("inherit") => parent.stroke.clone(),
                Some(value) => color(value)?,
            },
            stroke_width: match stroke_width {
                None | Some("inherit") => parent.stroke_width,
                Some(value) => length(value)?,
            },
            stroke_style: StrokeStyle {
                scaling: parse_vector_effect(vector_effect, parent.stroke_style.scaling)?,
                cap: match cap {
                    None | Some("inherit") => parent.stroke_style.cap,
                    Some("butt") => Cap::Butt,
                    Some("round") => Cap::Round,
                    Some("square") => Cap::Square,
                    Some(value) => return Err(format!("unsupported SVG stroke-linecap {value:?}")),
                },
                join: match join {
                    None | Some("inherit") => parent.stroke_style.join,
                    Some("miter") => Join::Miter,
                    Some("round") => Join::Round,
                    Some("bevel") => Join::Bevel,
                    Some(value) => {
                        return Err(format!("unsupported SVG stroke-linejoin {value:?}"));
                    }
                },
                miter_limit: match miter_limit {
                    None | Some("inherit") => parent.stroke_style.miter_limit,
                    Some(value) => finite_number(value)?,
                },
                dashes: match dashes {
                    None | Some("inherit") => parent.stroke_style.dashes.clone(),
                    Some("none") => Vec::new(),
                    Some(value) => svg_dasharray(value)?,
                },
                dash_offset: match dash_offset {
                    None | Some("inherit") => parent.stroke_style.dash_offset,
                    Some(value) => length(value)?,
                },
                ..StrokeStyle::default()
            },
            opacity: match opacity {
                None => 1.0,
                Some(value) => opacity_value(value)?,
            },
            visible: match visibility {
                None | Some("inherit") => parent.visible,
                Some("visible") => true,
                Some("hidden" | "collapse") => false,
                Some(value) => return Err(format!("unsupported SVG visibility {value:?}")),
            },
            blend: blend
                .map(Blend::parse_css)
                .transpose()?
                .unwrap_or(Blend::Normal),
            isolated: match isolation {
                None | Some("auto") => false,
                Some("isolate") => true,
                Some(value) => return Err(format!("unsupported SVG isolation value {value:?}")),
            },
            displayed: parent.displayed
                && match display {
                    None | Some("inline" | "block" | "inherit") => true,
                    Some("none") => false,
                    Some(value) => return Err(format!("unsupported SVG display {value:?}")),
                },
        };
        if paint.stroke_width < 0.0 {
            return Err("SVG stroke-width cannot be negative".into());
        }
        if let Some(scale) = node.attribute(STROKE_SCALE_ATTRIBUTE) {
            let scale = finite_number(scale.trim())?;
            if !(is_shape(node.tag_name().name()) || node.has_tag_name("use"))
                || vector_effect != Some("non-scaling-stroke")
                || scale <= 0.0
                || stroke_width.is_none_or(|width| width == "inherit")
                || (dashes.is_none_or(|dashes| dashes == "inherit")
                    && !parent.stroke_style.dashes.is_empty())
                || (dash_offset.is_none_or(|offset| offset == "inherit")
                    && parent.stroke_style.dash_offset != 0.0)
            {
                return Err("invalid SVG uniform stroke scale metadata".into());
            }
            paint.stroke_width /= scale;
            if !paint.stroke_width.is_finite() {
                return Err("SVG uniform stroke width out of range".into());
            }
            paint.stroke_style.scale(scale.recip())?;
            paint.stroke_style.scaling = StrokeScaling::Uniform;
        }
        paint.stroke_style.validate()?;
        Ok(paint)
    }
}

fn svg_dasharray(value: &str) -> Result<Vec<f64>, String> {
    let mut dashes = Vec::new();
    for group in value.split(',') {
        let mut words = group.split_ascii_whitespace().peekable();
        if words.peek().is_none() {
            return Err("expected a dash length in SVG stroke-dasharray".into());
        }
        for word in words {
            if dashes.len() == crate::MAX_STROKE_DASHES {
                return Err("SVG stroke-dasharray has too many lengths".into());
            }
            dashes.push(length(word)?);
        }
    }
    normalize_dashes(dashes)
}

fn opacity_value(value: &str) -> Result<f64, String> {
    let number = match value.strip_suffix('%') {
        Some(value) => finite_number(value)? / 100.0,
        None => finite_number(value)?,
    };
    Ok(number.clamp(0.0, 1.0))
}

fn color(value: &str) -> Result<String, String> {
    if value.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Ok(value.to_owned());
    }
    let normalized = match value.to_ascii_lowercase().as_str() {
        "none" => "none",
        "black" => "#000000",
        "silver" => "#c0c0c0",
        "gray" | "grey" => "#808080",
        "white" => "#ffffff",
        "maroon" => "#800000",
        "red" => "#ff0000",
        "purple" => "#800080",
        "fuchsia" | "magenta" => "#ff00ff",
        "green" => "#008000",
        "lime" => "#00ff00",
        "olive" => "#808000",
        "yellow" => "#ffff00",
        "navy" => "#000080",
        "blue" => "#0000ff",
        "teal" => "#008080",
        "aqua" | "cyan" => "#00ffff",
        "orange" => "#ffa500",
        _ => return Err(format!("unsupported SVG paint {value:?}")),
    };
    Ok(normalized.to_owned())
}

fn to_layer(
    node: Node<'_, '_>,
    id: String,
    paint: &Paint,
    viewport: (f64, f64),
    gradient: Option<crate::gradient::Gradient>,
) -> Result<Layer, String> {
    let get = |name| node.attribute(name).map(length).transpose();
    let required = |name| get(name)?.ok_or_else(|| format!("missing SVG attribute {name:?}"));
    let zero = |name| Ok::<_, String>(get(name)?.unwrap_or(0.0));
    let mut d = None;
    let (kind, x, y, width, height) = match node.tag_name().name() {
        "rect" => {
            if zero("rx")? != 0.0 || zero("ry")? != 0.0 {
                return Err("rounded SVG rectangles are unsupported".into());
            }
            (
                Shape::Rectangle,
                zero("x")?,
                zero("y")?,
                required("width")?,
                required("height")?,
            )
        }
        tag @ ("circle" | "ellipse") => {
            let (rx, ry) = if tag == "circle" {
                let r = required("r")?;
                (r, r)
            } else {
                (required("rx")?, required("ry")?)
            };
            (
                Shape::Ellipse,
                zero("cx")? - rx,
                zero("cy")? - ry,
                2.0 * rx,
                2.0 * ry,
            )
        }
        tag @ ("path" | "line" | "polyline" | "polygon") => {
            d = Some(match tag {
                "path" => path::parse(node.attribute("d").ok_or("missing SVG path data")?)?,
                "line" => path::line([zero("x1")?, zero("y1")?], [zero("x2")?, zero("y2")?])?,
                _ => path::point_list(
                    node.attribute("points").ok_or("missing SVG points list")?,
                    tag == "polygon",
                )?,
            });
            (Shape::Path, 0.0, 0.0, viewport.0, viewport.1)
        }
        _ => unreachable!(),
    };
    let stroke = if paint.stroke_width == 0.0 {
        "none"
    } else {
        &paint.stroke
    };
    let stroke_width = if stroke == "none" {
        super::default_stroke_width()
    } else {
        paint.stroke_width
    };
    Ok(Layer {
        kind,
        id,
        name: node
            .attribute("data-name")
            .map(super::presentation::parse_name)
            .transpose()?
            .flatten(),
        blend: paint.blend,
        x,
        y,
        width,
        height,
        fill: gradient.as_ref().map_or_else(
            || paint.fill.clone(),
            |gradient| gradient.stops()[0].color.clone(),
        ),
        fill_token: None,
        stroke_token: None,
        gradient,
        pattern: None,
        effects: Vec::new(),
        fill_rule: paint.fill_rule,
        stroke: stroke.to_owned(),
        stroke_width,
        stroke_style: paint.stroke_style.clone(),
        adjustment: None,
        clip_grade: None,
        d,
        points: None,
        view_width: matches!(kind, Shape::Path).then_some(width),
        view_height: matches!(kind, Shape::Path).then_some(height),
        transform: None,
        raster: None,
        typography: None,
        envelope: None,
        shape_cache: Default::default(),
        instance: None,
        keyframes: Vec::new(),
        span: None,
        opacity: paint.opacity,
        visible: paint.visible && paint.displayed,
        onion: true,
        keep_area: false,
        guide: false,
        locked: false,
        track_locked: false,
        editorial_label: None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, to_value};

    use super::*;

    #[test]
    fn fractional_svg_viewports_keep_sizes_and_clip_in_local_coordinates() {
        let input = r##"<svg width="2.500000000000013" height="4.125" viewBox="5 8 2.500000000000013 4.125">
            <defs><clipPath id="mask"><path d="M5 8 L7 8 L7 11 L5 11 Z"/></clipPath></defs>
            <g id="cut" clip-path="url(#mask)"><rect id="fill" x="4" y="6" width="7" height="9" fill="#ed6100"/></g>
        </svg>"##;
        let doc = Document::from_svg(input).unwrap();
        let viewport = &doc.artboards()[0];
        assert_eq!(viewport.width, 2.500_000_000_000_013);
        assert_eq!(viewport.height, 4.125);
        let exported = doc.svg().unwrap();
        assert!(exported.contains(r#"viewBox="5 8 2.500000000000013 4.125""#));
        assert!(exported.contains("clipPath"));
        let reopened = Document::from_svg(&exported).unwrap();
        assert_eq!(reopened.svg().unwrap(), exported);
        assert_eq!(
            reopened.render_png(None, 2, None).unwrap(),
            doc.render_png(None, 2, None).unwrap()
        );
        let fallback = Document::from_svg(r#"<svg viewBox="0 0 2.5 4.25"/>"#).unwrap();
        assert_eq!(fallback.inspect()["width"], 2.5);
        assert_eq!(fallback.inspect()["height"], 4.25);
        for size in ["0.8", "NaN", "4294967295.5"] {
            assert!(Document::from_svg(&format!(r#"<svg width="{size}" height="1"/>"#)).is_err());
        }
    }

    #[test]
    fn imports_reference_shapes_as_editable_layers_in_paint_order() {
        let document = Document::from_svg(
            r##"<?xml version="1.0"?>
            <svg xmlns="http://www.w3.org/2000/svg" width="192" height="96" viewBox="0 0 192 96">
              <title>Sample</title>
              <g id="Layer_1" data-name="Artwork">
                <rect x="8.25" y="6.75" width="24.5" height="15.25" fill="#23ab02"/>
                <circle id="circle" cx="40" cy="48" r="20" fill="#ff6535"/>
                <g id="outside"><ellipse cx="4" cy="13" rx="8" ry="6" fill="#cc22aa"/></g>
              </g>
              <rect id="layer-1" width="1" height="1"/>
            </svg>"##,
        )
        .unwrap();
        let state = to_value(&document).unwrap();
        assert_eq!(state["selection"], json!(null));
        assert_eq!(state["layers"][0]["id"], "layer-2");
        assert_eq!(state["layers"][0]["x"], 8.25);
        assert_eq!(state["layers"][1]["id"], "circle");
        assert_eq!(state["layers"][1]["kind"], "ellipse");
        assert_eq!(state["layers"][1]["width"], 40.0);
        assert_eq!(state["layers"][2]["id"], "outside");
        assert_eq!(state["layers"][2]["x"], -4.0);
        assert_eq!(state["layers"][3]["id"], "layer-1");
        assert_eq!(state["layers"][3]["fill"], "#000000");
        let round_trip = Document::from_svg(&document.svg().unwrap()).unwrap();
        assert_eq!(to_value(round_trip).unwrap(), state);
    }

    #[test]
    fn accepts_view_box_translation_and_inherited_paint() {
        let imported = Document::from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100px" height="60"
                    viewBox="10 20 50 30">
              <g fill="#123" transform="translate(3 4) scale(2)" stroke="#abc">
                <g visibility="hidden">
                  <rect width="1" height="1"/>
                  <rect id="tile" x="5" y="9" width="10" height="8" visibility="visible"
                        style="stroke-width: 2px; fill: red; opacity: 75%"/>
                </g>
              </g>
            </svg>"##,
        )
        .unwrap();
        let state = to_value(&imported).unwrap();
        assert_eq!(state["layers"][0]["visible"], false);
        let tile = &state["layers"][1];
        assert_eq!(tile["x"], 5.0);
        assert_eq!(tile["y"], 9.0);
        assert_eq!(tile["width"], 10.0);
        assert_eq!(tile["height"], 8.0);
        assert_eq!(
            state["groups"][0]["transform"],
            json!([4.0, 0.0, 0.0, 4.0, -14.0, -32.0])
        );
        assert_eq!(tile["fill"], "#ff0000");
        assert_eq!(tile["stroke"], "#abc");
        assert_eq!(tile["stroke_width"], 2.0);
        assert_eq!(tile["opacity"], 0.75);
        assert_eq!(tile["visible"], true);
    }

    #[test]
    fn preserves_scaled_and_stroked_compound_paths_and_allows_anchor_edits() {
        let mut original = Document::new(96, 64).unwrap();
        original
            .edit(&[
                json!({"op": "create", "kind": "path", "id": "logo", "x": 7, "y": -1,
                    "width": 48, "height": 32, "d": "M0 0 L32 0 L32 24 Z M5 4 L24 4 L24 18 Z",
                    "fill": "#135", "stroke": "#ace", "stroke_width": 2.5, "fill_rule": "evenodd"}),
                json!({"op": "set", "id": "logo", "width": 72, "height": 16}),
            ])
            .unwrap();
        let svg = original.svg().unwrap();
        let mut imported = Document::from_svg(&svg).unwrap();
        assert_eq!(imported.svg().unwrap(), svg);
        assert_eq!(
            imported.points("logo").unwrap(),
            original.points("logo").unwrap()
        );
        imported
            .edit(&[
                json!({"op": "move_point", "id": "logo", "segment": 2, "point": 0, "x": 30, "y": 12}),
                json!({"op": "set", "id": "logo", "fill_rule": "nonzero"}),
            ])
            .unwrap();
        let changed = imported.svg().unwrap();
        assert!(changed.contains("L30 12"));
        assert!(!changed.contains("fill-rule"));
    }

    #[test]
    fn imports_line_polyline_and_polygon_as_editable_paths() {
        let mut document = Document::from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="64">
              <g fill="#123" stroke="#ace" stroke-width="2">
                <line id="axis" x2="27px" y2="24" transform="translate(2 3) scale(2 1)"/>
                <polyline id="open" points="1,2 16,22 24,6"/>
                <polygon id="closed" points="4,8 20,18 33,12" fill-rule="evenodd"/>
              </g>
            </svg>"##,
        )
        .unwrap();
        let before = to_value(&document).unwrap();
        assert_eq!(before["layers"][0]["kind"], "path");
        assert_eq!(before["layers"][0]["d"], "M 0 0 L 27 24");
        assert_eq!(before["layers"][0]["stroke_width"], 2.0);
        assert_eq!(before["layers"][1]["d"], "M 1 2 L 16 22 L 24 6");
        assert_eq!(before["layers"][2]["d"], "M 4 8 L 20 18 L 33 12 Z");
        assert_eq!(before["layers"][2]["fill_rule"], "evenodd");
        document
            .edit(&[
                json!({"op":"move_point", "id":"closed", "segment":2, "point":0, "x":34, "y":11}),
            ])
            .unwrap();
        let svg = document.svg().unwrap();
        assert!(svg.contains("M 4 8 L 20 18 L 34 11 Z"));
        assert!(svg.contains("transform=\"translate(2 3) scale(2 1)\""));
        assert_eq!(Document::from_svg(&svg).unwrap().svg().unwrap(), svg);
    }

    #[test]
    fn retains_editable_group_affines_and_collapses_singletons() {
        let mut document = Document::from_svg(r##"
            <svg xmlns="http://www.w3.org/2000/svg" width="120" height="96">
              <g id="wrapper" transform="translate(12 3)">
                <g id="editable" transform="rotate(90 5 5)">
                  <g id="reflected" transform="scale(2 -3)">
                    <rect x="3" y="4" width="20" height="10" stroke="#a11" stroke-width="2"/>
                  </g>
                  <path id="pin" d="M1 2 L4 8" transform="matrix(1 .25 .5 1 6 8) translate(9 10) scale(3 2)"/>
                </g>
              </g>
            </svg>
        "##).unwrap();
        let state = document.inspect();
        assert_eq!(state["groups"].as_array().unwrap().len(), 1);
        assert_eq!(state["groups"][0]["id"], "editable");
        assert_eq!(state["groups"][0]["members"], json!(["reflected", "pin"]));
        assert_eq!(
            state["groups"][0]["transform"],
            json!([0.0, 1.0, -1.0, 0.0, 22.0, 3.0])
        );
        assert_eq!(state["layers"][0]["x"], 3.0);
        assert_eq!(state["layers"][0]["stroke_width"], 2.0);
        assert_eq!(
            state["layers"][0]["transform"],
            json!([2.0, 0.0, 0.0, -3.0, 0.0, 0.0])
        );
        assert_eq!(state["layers"][1]["x"], 9.0);
        assert_eq!(
            state["layers"][1]["transform"],
            json!([1.0, 0.25, 0.5, 1.0, 6.0, 8.0])
        );
        let initial_svg = document.svg().unwrap();
        assert_eq!(
            Document::from_svg(&initial_svg).unwrap().svg().unwrap(),
            initial_svg
        );
        document
            .edit(&[
                json!({"op":"ungroup","id":"editable"}),
                json!({"op":"move_point","id":"pin","segment":1,"point":0,"x":5,"y":11}),
            ])
            .unwrap();
        assert_eq!(
            document.inspect()["layers"][0]["transform"],
            json!([0.0, 2.0, 3.0, 0.0, 22.0, 3.0])
        );
        assert_eq!(document.inspect()["layers"][1]["d"], "M1 2 L5 11");
    }

    #[test]
    fn clones_shared_clip_geometry_into_independently_editable_masks() {
        let mut document = Document::from_svg(
            r##"
            <svg xmlns="http://www.w3.org/2000/svg" width="96" height="64">
              <defs><clipPath id="local" clip-rule="evenodd" transform="translate(8 9)">
                <path id="holes" d="M0 0 H20 V20 H0 Z M5 5 H15 V15 H5 Z" transform="scale(-1 1)"/>
              </clipPath></defs>
              <g id="first" transform="rotate(90)" clip-path="url(#local)">
                <rect id="a" width="30" height="60" fill="#abc"/>
              </g>
              <g id="second" clip-path="url('#local')">
                <ellipse id="b" cx="10" cy="12" rx="6" ry="9" fill="#e11"/>
              </g>
            </svg>
        "##,
        )
        .unwrap();
        let state = document.inspect();
        assert_eq!(state["groups"][0]["members"], json!(["holes", "a"]));
        assert_eq!(state["groups"][1]["members"], json!(["layer-1", "b"]));
        assert_eq!(
            state["layers"][0]["transform"],
            json!([-1.0, 0.0, 0.0, 1.0, 8.0, 9.0])
        );
        assert_eq!(state["layers"][0]["fill_rule"], "evenodd");
        assert_eq!(state["layers"][0]["fill"], "none");
        assert_eq!(state["layers"][0]["d"], state["layers"][2]["d"]);
        let svg = document.svg().unwrap();
        assert_eq!(svg.matches("clip-rule=\"evenodd\"").count(), 2);
        assert_eq!(Document::from_svg(&svg).unwrap().svg().unwrap(), svg);
        document
            .edit(&[
                json!({"op":"unclip","id":"first"}),
                json!({"op":"move_point","id":"holes","segment":1,"point":0,"x":25,"y":0}),
            ])
            .unwrap();
        assert_eq!(document.inspect()["groups"][1]["clip"], "layer-1");
        assert_eq!(
            document.inspect()["layers"][2]["d"],
            state["layers"][2]["d"]
        );
    }

    #[test]
    fn restores_native_repaint_as_one_editable_mask() {
        let mut original = Document::new(100, 100).unwrap();
        original.edit(&[
            json!({"op":"create","id":"art","kind":"ellipse","x":2,"y":4,"width":85,"height":85}),
            json!({"op":"create","id":"silhouette","kind":"path","x":3,"y":6,"width":40,"height":30,
                "d":"M0 0 L35 2 L31 27 L0 20 Z M10 9 L20 10 L20 16 L10 16 Z","fill_rule":"evenodd"}),
            json!({"op":"group","id":"cover","members":["art","silhouette"]}),
            json!({"op":"transform","id":"cover","matrix":[0,1,-1,0,80,5]}),
            json!({"op":"transform","id":"silhouette","matrix":[1,0,0.25,1,3,4]}),
            json!({"op":"set","id":"silhouette","width":60,"height":15}),
            json!({"op":"clip","id":"cover","mask":"silhouette"}),
            json!({"op":"set","id":"silhouette","fill":"#ffa","stroke":"#a23","stroke_width":2,"opacity":0.75}),
        ]).unwrap();
        let svg = original.svg().unwrap();
        let mut imported = Document::from_svg(&svg).unwrap();
        assert_eq!(imported.svg().unwrap(), svg);
        let state = imported.inspect();
        assert_eq!(state["groups"][0]["members"], json!(["silhouette", "art"]));
        assert_eq!(state["groups"][0]["clip"], "silhouette");
        assert_eq!(state["layers"][0]["fill_rule"], "evenodd");
        assert_eq!(state["layers"][0]["opacity"], 0.75);
        imported
            .edit(&[json!({"op":"unclip","id":"cover"})])
            .unwrap();
        let released = imported.svg().unwrap();
        assert!(!released.contains("<use"));
        assert!(
            released
                .contains("fill=\"#ffa\" opacity=\"0.75\" fill-rule=\"evenodd\" stroke=\"#a23\"")
        );
        assert_eq!(
            Document::from_svg(&released).unwrap().svg().unwrap(),
            released
        );
    }

    #[test]
    fn rejects_missing_unsafe_or_unsupported_clip_definitions_and_references() {
        for (inside, expected) in [
            (
                "<g clip-path='url(https://example.org/a.svg#clip)'><rect width='4' height='2'/></g>",
                "local clipPath",
            ),
            (
                "<g clip-path='url(#missing)'><rect width='4' height='2'/></g>",
                "unknown SVG clipPath",
            ),
            (
                "<clipPath id='c'><rect width='4' height='2'/></clipPath>",
                "unsupported SVG element",
            ),
            (
                "<defs><clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='4' height='2'/></clipPath></defs>",
                "userSpaceOnUse",
            ),
            (
                "<defs><clipPath id='c'><g><rect width='4' height='2'/></g></clipPath></defs>",
                "single supported shape",
            ),
            (
                "<defs><clipPath id='c'><rect width='4' height='2'/><rect width='9' height='4'/></clipPath></defs>",
                "single supported shape",
            ),
            (
                "<defs><clipPath id='c'><rect width='4' height='2'/></clipPath><clipPath id='c'><path d='M0 0 L4 2'/></clipPath></defs>",
                "ambiguous SVG clipPath ID",
            ),
            (
                "<defs><clipPath id='c'><use href='external.svg#rect'/></clipPath></defs>",
                "single supported shape",
            ),
            (
                "<defs><clipPath id='c'><path d='M0 0 L4 2' clip-path='url(#c)'/></clipPath></defs>",
                "unsupported SVG attribute",
            ),
            (
                "<defs><linearGradient id='c'/></defs>",
                "gradient requires 2",
            ),
            (
                "<g><use href='https://example.org/a.svg#clip'/></g>",
                "native clip repaint pattern",
            ),
            (
                "<defs><clipPath id='c'><rect id='shape' width='4' height='2'/></clipPath></defs><g><use href='file.svg#shape'/><g clip-path='url(#c)'><rect width='4' height='2'/></g></g>",
                "local clip silhouette",
            ),
            (
                "<defs><clipPath id='c' transform='translate(2)'><rect id='shape' width='4' height='2'/></clipPath></defs><g><use href='#shape'/><g clip-path='url(#c)'><rect width='4' height='2'/></g></g>",
                "untransformed clipPath",
            ),
            (
                "<rect width='4' height='2' clip-path='url(#c)'/>",
                "unsupported SVG attribute",
            ),
        ] {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32">{inside}</svg>"#
            );
            let error = Document::from_svg(&source).unwrap_err();
            assert!(error.contains(expected), "{inside}: {error}");
        }
    }

    #[test]
    fn bounds_expansion_of_reused_clip_geometry() {
        let inside = "<g clip-path='url(#m)'><rect width='3' height='4'/></g>".repeat(64);
        let path = " L1 1".repeat(30_000);
        let source = format!(
            "<svg width='64' height='48'><defs><clipPath id='m'><path d='M0 0{path}'/></clipPath></defs>{inside}</svg>"
        );
        assert!(source.len() < MAX_BYTES);
        assert!(
            Document::from_svg(&source)
                .unwrap_err()
                .contains("expanded SVG clip geometry")
        );
    }

    #[test]
    fn imports_content_at_the_depth_limit_and_refuses_the_next_level() {
        let source = |wrappers: usize| {
            format!(
                r##"<svg width="80" height="16">
                    <defs><clipPath id="mask"><rect id="cutout" width="4" height="4"/></clipPath></defs>
                    <rect id="behind" width="80" height="16" fill="#135678"/>
                    {}<g id="deep-clip" clip-path="url(#mask)" opacity=".5">
                        <rect id="deep-fill" width="7" height="7" fill="#f47c12"/>
                    </g>{}
                    <rect id="above" x="75" width="5" height="5" fill="#8de151"/>
                </svg>"##,
                r#"<g transform="translate(1 0)">"#.repeat(wrappers),
                "</g>".repeat(wrappers),
            )
        };
        // Excluding the root, the clipping group and its visible leaf use two levels.
        let doc = Document::from_svg(&source(MAX_DEPTH - 2)).unwrap();
        assert_eq!(doc.layers.len(), 4);
        assert_eq!(doc.layers[0].id, "behind");
        assert_eq!(doc.layers[2].id, "deep-fill");
        assert_eq!(doc.layers[3].id, "above");
        let [group] = doc.groups.as_slice() else {
            panic!("pure transform wrappers collapse to one editable clipping group");
        };
        assert_eq!(group.id, "deep-clip");
        assert_eq!(group.clip.as_deref(), Some(doc.layers[1].id.as_str()));
        assert_eq!(group.members[1], "deep-fill");
        assert_eq!(group.opacity, 0.5);
        assert_eq!(
            serde_json::to_value(group.transform).unwrap(),
            json!([1., 0., 0., 1., (MAX_DEPTH - 2) as f64, 0.])
        );

        let error = Document::from_svg(&source(MAX_DEPTH - 1)).unwrap_err();
        assert!(error.starts_with("at <rect> on line "), "{error}");
        assert!(
            error.ends_with("SVG nesting exceeds the depth limit of 64"),
            "{error}"
        );
    }

    #[test]
    fn rejects_unsupported_visual_features_and_malformed_input() {
        for (source, expected) in [
            ("<svg width='5' height='6'><rect></svg>", "invalid SVG XML"),
            (
                "<!DOCTYPE svg><svg width='5' height='6'/>",
                "invalid SVG XML",
            ),
            (
                "<?xml-stylesheet href='colours.css'?><svg width='5' height='6'/>",
                "processing instructions",
            ),
            (
                "<svg width='5' height='6'><image href='art.png'/></svg>",
                "unsupported SVG element",
            ),
            (
                "<svg width='5' height='6'><rect width='3' height='4' rx='1'/></svg>",
                "rounded",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' style='filter: url(#effect)'/></svg>",
                "unsupported SVG style property",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' fill='url(#gradient)'/></svg>",
                "unsupported SVG paint",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' transform='rotate(30,0)'/></svg>",
                "invalid SVG transform",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3' transform='scale(0)'/></svg>",
                "invertible",
            ),
            (
                "<svg width='5' height='6'><g opacity='oops'><path d='M1 2 L2 3'/></g></svg>",
                "finite SVG number",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 A3 4 5 2 0 6 7'/></svg>",
                "invalid SVG path data",
            ),
            (
                "<svg width='5' height='6'><path d='M1 2 L2 3'><animate/></path></svg>",
                "animation",
            ),
            (
                "<svg width='5' height='6'><rect width='3' height='4' transform='scale(2 3,)' stroke='red'/></svg>",
                "invalid comma",
            ),
        ] {
            let error = Document::from_svg(source).unwrap_err();
            assert!(error.contains(expected), "{source}: {error}");
        }
        let deep = format!(
            "<svg width='5' height='6'>{}{}</svg>",
            "<g>".repeat(MAX_DEPTH + 1),
            "</g>".repeat(MAX_DEPTH + 1)
        );
        assert!(
            Document::from_svg(&deep)
                .unwrap_err()
                .contains("depth limit")
        );
        assert!(
            Document::from_svg(&" ".repeat(MAX_BYTES + 1))
                .unwrap_err()
                .contains("byte input limit")
        );
    }
}
