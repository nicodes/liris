use std::collections::HashMap;

use roxmltree::Node;

use super::{
    FillRule, Layer, MAX_BYTES, MAX_DEPTH, Paint, Transform, element_children, is_shape,
    load_shape, parse_transform, valid_layer_id,
};

struct Clip {
    mask: Layer,
    transformed_coordinates: bool,
}

pub(super) struct Definitions {
    clips: HashMap<String, Clip>,
    expanded_bytes: usize,
}

impl Definitions {
    pub(super) fn collect(
        root: Node<'_, '_>,
        viewport: (f64, f64),
        ids: &HashMap<&str, usize>,
    ) -> Result<Self, String> {
        let mut clips = HashMap::new();
        for defs in root.descendants().filter(|node| node.has_tag_name("defs")) {
            super::at_element(defs, || {
                if defs.tag_name().namespace() != root.tag_name().namespace()
                    || !defs
                        .parent_element()
                        .is_some_and(|node| matches!(node.tag_name().name(), "svg" | "g"))
                {
                    return Err("SVG defs must belong to a group or the viewport".into());
                }
                let ancestors: Vec<_> = defs
                    .ancestors()
                    .skip(1)
                    .filter(Node::is_element)
                    .take(MAX_DEPTH + 1)
                    .collect();
                if ancestors.len() > MAX_DEPTH {
                    return Err(format!(
                        "SVG nesting exceeds the depth limit of {MAX_DEPTH}"
                    ));
                }
                let mut ancestor_paint = Paint::default();
                for ancestor in ancestors.into_iter().rev() {
                    ancestor_paint = Paint::for_node(ancestor, &ancestor_paint)?;
                }
                if !ancestor_paint.visible
                    && element_children(defs).any(|node| !super::gradient::is_gradient(node))
                {
                    return Err(
                        "clip definitions with inherited hidden visibility are unsupported".into(),
                    );
                }
                only_attributes(defs, &["id"])?;
                for clip in element_children(defs).filter(|node| {
                    !super::gradient::is_gradient(*node)
                        && !super::appearance::has_definitions(*node)
                }) {
                    let (id, layer) =
                        super::at_element(clip, || parse_definition(clip, viewport, ids))?;
                    clips.insert(id, layer);
                }
                Ok(())
            })?;
        }
        Ok(Self {
            clips,
            expanded_bytes: 0,
        })
    }

    fn get(&self, id: &str) -> Result<&Clip, String> {
        self.clips
            .get(id)
            .ok_or_else(|| format!("unknown SVG clipPath reference #{id}"))
    }

    pub(super) fn instantiate(
        &mut self,
        id: &str,
        paint: Option<MaskPaint>,
    ) -> Result<Layer, String> {
        let mask = &self.get(id)?.mask;
        let bytes = mask.d.as_ref().map_or(0, |path| path.as_str().len()) + 128;
        if self.expanded_bytes + bytes > MAX_BYTES {
            return Err("expanded SVG clip geometry exceeds the input byte limit".into());
        }
        let mut mask = mask.clone();
        self.expanded_bytes += bytes;
        if let Some(paint) = paint {
            mask.fill = paint.fill;
            mask.gradient = paint.gradient;
            mask.stroke = paint.stroke;
            mask.stroke_width = paint.stroke_width;
            mask.stroke_style = paint.stroke_style;
            mask.opacity = paint.opacity;
            mask.visible = paint.visible;
            mask.blend = paint.blend;
        }
        Ok(mask)
    }
}

fn only_attributes(node: Node<'_, '_>, allowed: &[&str]) -> Result<(), String> {
    for attribute in node.attributes() {
        if attribute.namespace().is_some() || !allowed.contains(&attribute.name()) {
            return Err(format!("unsupported SVG attribute {:?}", attribute.name()));
        }
    }
    Ok(())
}

fn parse_definition(
    clip: Node<'_, '_>,
    viewport: (f64, f64),
    ids: &HashMap<&str, usize>,
) -> Result<(String, Clip), String> {
    if !clip.has_tag_name("clipPath")
        || clip
            .parent_element()
            .map(|node| node.tag_name().namespace())
            != Some(clip.tag_name().namespace())
    {
        return Err(format!(
            "unsupported SVG element <{}> in defs",
            clip.tag_name().name()
        ));
    }
    only_attributes(clip, &["id", "clipPathUnits", "transform", "clip-rule"])?;
    let id = clip
        .attribute("id")
        .filter(|id| valid_layer_id(id))
        .ok_or("clipPath requires a valid ID")?;
    if ids.get(id) != Some(&1) {
        return Err(format!("ambiguous SVG clipPath ID {id:?}"));
    }
    if clip
        .attribute("clipPathUnits")
        .is_some_and(|units| units.trim() != "userSpaceOnUse")
    {
        return Err("SVG clipPathUnits must be userSpaceOnUse".into());
    }
    let mut children = element_children(clip);
    let shape = children
        .next()
        .ok_or("clipPath requires a single supported shape")?;
    if children.next().is_some()
        || !is_shape(shape.tag_name().name())
        || shape.tag_name().namespace() != clip.tag_name().namespace()
    {
        return Err("clipPath requires a single supported shape".into());
    }
    // Clip silhouettes need only geometry and the vector effect carried into a
    // repaint use. Uniform stroke metadata belongs to the painted use itself.
    for attribute in shape.attributes() {
        if attribute.name() != "vector-effect"
            && (super::PRESENTATION.contains(&attribute.name())
                || matches!(attribute.name(), "style" | super::STROKE_SCALE_ATTRIBUTE))
        {
            return Err(format!(
                "unsupported SVG clip geometry paint {:?}",
                attribute.name()
            ));
        }
    }
    let rule = shape
        .attribute("clip-rule")
        .or_else(|| clip.attribute("clip-rule"));
    let paint = Paint {
        fill: "none".into(),
        stroke_style: super::StrokeStyle {
            scaling: super::parse_vector_effect(
                shape.attribute("vector-effect"),
                super::StrokeScaling::Transform,
            )?,
            ..super::StrokeStyle::default()
        },
        fill_rule: match rule.map(str::trim) {
            None | Some("nonzero") => FillRule::Nonzero,
            Some("evenodd") => FillRule::Evenodd,
            Some(value) => return Err(format!("unsupported SVG clip-rule {value:?}")),
        },
        ..Paint::default()
    };
    let transform = clip
        .attribute("transform")
        .map(parse_transform)
        .transpose()?
        .unwrap_or(Transform::IDENTITY);
    let shape_id = shape.attribute("id").unwrap_or_default();
    let (mut layer, inner) = load_shape(
        shape,
        "_clip_geometry".into(),
        &paint,
        viewport,
        super::ImportMode::Clip,
        None,
    )?;
    let mut composed = transform.compose(inner)?;
    // A later repaint adds stroke in the silhouette's source coordinates.
    // Keep the matrix even when baking it into an unpainted shape looks equal.
    composed.preserve_matrix();
    composed.apply_to_layer(&mut layer)?;
    layer.id = shape_id.to_owned();
    if let Some(blend) = shape.attribute("data-blend") {
        layer.blend = super::Blend::parse_css(blend)?;
    }
    Ok((
        id.to_owned(),
        Clip {
            mask: layer,
            transformed_coordinates: transform.matrix != super::Matrix::IDENTITY,
        },
    ))
}

pub(super) fn reference<'a, 'input>(node: Node<'a, 'input>) -> Result<Option<&'a str>, String> {
    let Some(value) = node.attribute("clip-path").map(str::trim) else {
        return Ok(None);
    };
    if value == "none" {
        return Ok(None);
    }
    let value = value
        .strip_prefix("url(")
        .and_then(|value| value.strip_suffix(')'))
        .map(str::trim)
        .ok_or("SVG clip-path must reference a local clipPath")?;
    let value = value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|inner| inner.strip_suffix('\''))
        })
        .unwrap_or(value);
    let id = value
        .strip_prefix('#')
        .filter(|id| valid_layer_id(id))
        .ok_or("SVG clip-path must reference a local clipPath")?;
    Ok(Some(id))
}

pub(super) struct MaskPaint {
    fill: String,
    gradient: Option<crate::gradient::Gradient>,
    stroke: String,
    stroke_width: f64,
    stroke_style: super::StrokeStyle,
    opacity: f64,
    visible: bool,
    blend: super::Blend,
}

pub(super) struct Repaint<'a, 'input> {
    pub(super) content: Node<'a, 'input>,
    pub(super) clip: &'a str,
    pub(super) paint: MaskPaint,
}

pub(super) fn native_pattern<'a, 'input>(
    graphics: &[Node<'a, 'input>],
    paint: &Paint,
    definitions: &Definitions,
    ids: &HashMap<&str, usize>,
    gradients: &mut super::gradient::Gradients,
) -> Result<Option<Repaint<'a, 'input>>, String> {
    if !graphics.iter().any(|node| node.has_tag_name("use")) {
        return Ok(None);
    }
    let (behind, group, above) = match graphics {
        [first, group, last] if first.has_tag_name("use") && last.has_tag_name("use") => {
            (Some(*first), *group, Some(*last))
        }
        [first, group] if first.has_tag_name("use") => (Some(*first), *group, None),
        [group, last] if last.has_tag_name("use") => (None, *group, Some(*last)),
        _ => return Err("unsupported SVG use outside the native clip repaint pattern".into()),
    };
    if !group.has_tag_name("g") {
        return Err("unsupported SVG use outside the native clip repaint pattern".into());
    }
    only_attributes(group, &["clip-path"])?;
    let id = reference(group)?.ok_or("expected a local clipPath beside the SVG use")?;
    let clip = definitions.get(id)?;
    if clip.transformed_coordinates {
        return Err("SVG clip repaint requires an untransformed clipPath coordinate system".into());
    }
    let mask = &clip.mask;
    if !valid_layer_id(&mask.id) || ids.get(mask.id.as_str()) != Some(&1) {
        return Err("ambiguous mask geometry referenced by SVG use".into());
    }
    let read_paint = |node: Node<'_, '_>| -> Result<Paint, String> {
        if node.tag_name().namespace() != group.tag_name().namespace() {
            return Err("foreign SVG use is unsupported".into());
        }
        only_attributes(
            node,
            &[
                "href",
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
                super::STROKE_SCALE_ATTRIBUTE,
                "opacity",
                "style",
            ],
        )?;
        if node
            .attribute("href")
            .and_then(|value| value.strip_prefix('#'))
            != Some(&mask.id)
            || element_children(node).next().is_some()
        {
            return Err("SVG use must refer to the local clip silhouette".into());
        }
        if let Some(style) = node.attribute("style") {
            let Some((name, value)) = style.trim().trim_end_matches(';').split_once(':') else {
                return Err("unsupported style on SVG clip use".into());
            };
            if name.trim() != "mix-blend-mode" || value.contains(';') {
                return Err("unsupported style on SVG clip use".into());
            }
        }
        let mut paint = Paint::for_node(node, paint)?;
        if paint.stroke_style.scaling == super::StrokeScaling::Transform {
            paint.stroke_style.scaling = mask.stroke_style.scaling;
        }
        Ok(paint)
    };
    let behind = behind.map(read_paint).transpose()?;
    let above = above.map(read_paint).transpose()?;
    if behind.as_ref().is_some_and(|paint| {
        paint.stroke != "none"
            || !matches!(
                (paint.fill_rule, mask.fill_rule),
                (FillRule::Nonzero, FillRule::Nonzero) | (FillRule::Evenodd, FillRule::Evenodd),
            )
    }) || above.as_ref().is_some_and(|paint| paint.fill != "none")
        || matches!((&behind, &above), (Some(behind), Some(above)) if behind.opacity != above.opacity || behind.blend != above.blend)
    {
        return Err("unsupported paint on SVG clip uses".into());
    }
    let common = behind
        .as_ref()
        .or(above.as_ref())
        .expect("at least one use");
    if mask.blend != super::Blend::Normal && mask.blend != common.blend {
        return Err("clip mask metadata and paint blend modes differ".into());
    }
    let fill = behind.as_ref().map_or("none", |paint| paint.fill.as_str());
    let gradient = gradients.paint(fill)?;
    let fill = gradient.as_ref().map_or_else(
        || fill.to_owned(),
        |gradient| gradient.stops()[0].color.clone(),
    );
    let mask_paint = MaskPaint {
        blend: common.blend,
        opacity: common.opacity,
        visible: common.visible && common.displayed,
        fill,
        gradient,
        stroke_width: above.as_ref().map_or(1.0, |paint| paint.stroke_width),
        stroke_style: above
            .as_ref()
            .map_or_else(super::StrokeStyle::default, |paint| {
                paint.stroke_style.clone()
            }),
        stroke: above.map_or_else(
            || "none".into(),
            |paint| {
                if paint.stroke_width == 0.0 {
                    "none".into()
                } else {
                    paint.stroke
                }
            },
        ),
    };
    Ok(Some(Repaint {
        content: group,
        clip: id,
        paint: mask_paint,
    }))
}
