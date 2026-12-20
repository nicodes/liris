use std::collections::HashMap;

use roxmltree::Node;

use super::{
    Layer, Paint, Transform, at_element, element_children, finite_number, is_shape, load_shape,
    parse_transform, valid_layer_id,
};
use crate::draw_appearance::{
    MAX_DRAW_EFFECTS, MAX_DRAW_PATTERNS,
    effects::{EffectKind, LiveEffect},
    pattern::{PatternFill, PatternTile, TileLayout},
};

pub(super) struct Appearance {
    pub(super) tiles: std::collections::BTreeMap<String, PatternTile>,
    bindings: HashMap<String, PatternFill>,
    filters: HashMap<String, Filter>,
}

#[derive(Clone)]
pub(super) struct Filter {
    pub(super) bounds: [f64; 4],
    pub(super) effects: Vec<LiveEffect>,
}

fn definition(node: Node<'_, '_>, tag: &str) -> bool {
    node.has_tag_name(tag)
        && node
            .parent_element()
            .is_some_and(|parent| parent.has_tag_name("defs"))
}

pub(super) fn has_definitions(node: Node<'_, '_>) -> bool {
    matches!(node.tag_name().name(), "pattern" | "filter")
        || node.has_tag_name("g")
            && node
                .attribute("id")
                .is_some_and(|id| id.starts_with("_liris_tile_art_"))
}

impl Appearance {
    pub(super) fn collect(
        root: Node<'_, '_>,
        ids: &HashMap<&str, usize>,
        viewport: (f64, f64),
    ) -> Result<Self, String> {
        let mut result = Self {
            tiles: Default::default(),
            bindings: HashMap::new(),
            filters: HashMap::new(),
        };
        let sources = root
            .descendants()
            .filter(|node| definition(*node, "g"))
            .filter_map(|node| node.attribute("id").map(|id| (id, node)))
            .collect::<HashMap<_, _>>();
        let mut imported_sources = HashMap::new();
        for node in root
            .descendants()
            .filter(|node| definition(*node, "pattern"))
        {
            at_element(node, || {
                if result.bindings.len() >= 1024 {
                    return Err("too many SVG pattern bindings".into());
                }
                let id = unique_id(node, ids)?;
                attributes(
                    node,
                    &[
                        "id",
                        "patternUnits",
                        "patternContentUnits",
                        "width",
                        "height",
                        "x",
                        "y",
                        "patternTransform",
                        "data-name",
                        "data-liris-tile",
                        "data-liris-swatch",
                        "data-liris-layout",
                        "data-liris-width",
                        "data-liris-height",
                        "data-liris-offset",
                    ],
                )?;
                if node.attribute("patternUnits") != Some("userSpaceOnUse")
                    || node
                        .attribute("patternContentUnits")
                        .is_some_and(|unit| unit != "userSpaceOnUse")
                {
                    return Err(
                        "editable SVG patterns require user-space tile and content units".into(),
                    );
                }
                let x = number(node, "x", Some(0.0))?;
                let y = number(node, "y", Some(0.0))?;
                let [width, height] = [number(node, "width", None)?, number(node, "height", None)?];
                let transform = node
                    .attribute("patternTransform")
                    .map(parse_transform)
                    .transpose()?
                    .unwrap_or(Transform::IDENTITY)
                    .compose(Transform::new([1.0, 0.0, 0.0, 1.0, x, y], true)?)?
                    .matrix;
                let source = node.attribute("data-liris-tile");
                let native = source.is_some();
                let source_id = source.unwrap_or(id);
                let swatch = if let Some(existing) = imported_sources.get(source_id) {
                    String::clone(existing)
                } else {
                    let candidate = node.attribute("data-liris-swatch").unwrap_or(id);
                    if !valid_layer_id(candidate) || candidate.len() > 96 {
                        return Err("unsupported SVG pattern identifier".into());
                    }
                    if result.tiles.contains_key(candidate)
                        || result.tiles.len() >= MAX_DRAW_PATTERNS
                    {
                        return Err(
                            "duplicate SVG pattern swatch or the swatch limit was exceeded".into(),
                        );
                    }
                    let art_node = if native {
                        sources
                            .get(source_id)
                            .filter(|_| ids.get(source_id) == Some(&1))
                            .copied()
                            .ok_or("missing SVG pattern artwork")?
                    } else {
                        node
                    };
                    if native {
                        attributes(art_node, &["id"])?;
                    }
                    let mut art = Vec::new();
                    motif(
                        art_node,
                        &Paint::default(),
                        Transform::IDENTITY,
                        viewport,
                        0,
                        &mut art,
                    )?;
                    let layout = match node.attribute("data-liris-layout") {
                        None | Some("grid") => TileLayout::Grid,
                        Some("brick-row") if native => TileLayout::BrickRow,
                        Some("brick-column") if native => TileLayout::BrickColumn,
                        _ => return Err("unsupported SVG pattern tile layout".into()),
                    };
                    let tile = PatternTile {
                        name: node
                            .attribute("data-name")
                            .map(crate::presentation::parse_name)
                            .transpose()?
                            .flatten()
                            .unwrap_or_else(|| candidate.into()),
                        width: if native {
                            number(node, "data-liris-width", None)?
                        } else {
                            width
                        },
                        height: if native {
                            number(node, "data-liris-height", None)?
                        } else {
                            height
                        },
                        offset: if native {
                            number(node, "data-liris-offset", None)?
                        } else {
                            0.5
                        },
                        layout,
                        art,
                    };
                    tile.validate()?;
                    // Native SVG explicitly repeats neighboring copies. Foreign SVG
                    // defaults to clipping artwork to a single tile.
                    if !native
                        && tile
                            .offsets(&tile.art_bounds()?)?
                            .iter()
                            .any(|offset| *offset != [0.0, 0.0])
                    {
                        return Err("an SVG pattern with artwork across clipped tile edges cannot remain editable".into());
                    }
                    result.tiles.insert(candidate.into(), tile);
                    imported_sources.insert(source_id, candidate.to_owned());
                    candidate.to_owned()
                };
                if native {
                    let tile = &result.tiles[&swatch];
                    if tile.period() != [width, height]
                        || x != 0.0
                        || y != 0.0
                        || tile.width != number(node, "data-liris-width", None)?
                        || tile.height != number(node, "data-liris-height", None)?
                        || tile.offset != number(node, "data-liris-offset", None)?
                    {
                        return Err(
                            "SVG pattern repeat dimensions differ from its editable tile".into(),
                        );
                    }
                    let copies = element_children(node)
                        .map(|copy| {
                            attributes(copy, &["href", "x", "y"])?;
                            if !copy.has_tag_name("use")
                                || local_url(copy.attribute("href").unwrap_or(""), false)
                                    != Some(source_id)
                                || element_children(copy).next().is_some()
                            {
                                return Err("unsupported SVG pattern artwork reference".into());
                            }
                            Ok([number(copy, "x", Some(0.0))?, number(copy, "y", Some(0.0))?])
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    if copies != tile.offsets(&tile.art_bounds()?)? {
                        return Err("SVG pattern copies differ from its editable tile".into());
                    }
                }
                let binding = PatternFill {
                    pattern: swatch,
                    transform,
                };
                binding.validate()?;
                result.bindings.insert(id.into(), binding);
                Ok(())
            })?;
        }
        if sources
            .keys()
            .any(|id| id.starts_with("_liris_tile_art_") && !imported_sources.contains_key(id))
        {
            return Err("unreferenced SVG tile artwork definition".into());
        }
        for node in root
            .descendants()
            .filter(|node| definition(*node, "filter"))
        {
            let id = unique_id(node, ids)?;
            if result.filters.len() >= 1024 {
                return Err("too many SVG filters".into());
            }
            let effects = at_element(node, || parse_filter(node))?;
            result.filters.insert(id.into(), effects);
        }
        Ok(result)
    }

    pub(super) fn pattern(&self, paint: &str) -> Option<PatternFill> {
        self.bindings.get(local_url(paint, true)?).cloned()
    }

    pub(super) fn filter(&self, node: Node<'_, '_>) -> Result<Option<Filter>, String> {
        node.attribute("filter")
            .filter(|paint| *paint != "none")
            .map(|paint| {
                self.filters
                    .get(local_url(paint, true).unwrap_or(""))
                    .cloned()
                    .ok_or_else(|| "unknown or external SVG filter reference".into())
            })
            .transpose()
    }
}

fn unique_id<'a>(node: Node<'a, '_>, ids: &HashMap<&str, usize>) -> Result<&'a str, String> {
    node.attribute("id")
        .filter(|id| ids.get(id) == Some(&1) && valid_layer_id(id))
        .ok_or_else(|| "expected a unique local SVG definition ID".into())
}

fn local_url(value: &str, wrapped: bool) -> Option<&str> {
    let value = if wrapped {
        value
            .trim()
            .strip_prefix("url(")?
            .strip_suffix(')')?
            .trim()
            .trim_matches(['\'', '"'])
    } else {
        value
    };
    value.strip_prefix('#').filter(|id| valid_layer_id(id))
}

fn number(node: Node<'_, '_>, attr: &str, default: Option<f64>) -> Result<f64, String> {
    node.attribute(attr)
        .map(finite_number)
        .transpose()?
        .or(default)
        .ok_or_else(|| format!("missing SVG {attr}"))
}

fn attributes(node: Node<'_, '_>, allowed: &[&str]) -> Result<(), String> {
    if node.tag_name().namespace() != node.document().root_element().tag_name().namespace()
        || node
            .attributes()
            .any(|attr| attr.namespace().is_some() || !allowed.contains(&attr.name()))
    {
        return Err(format!(
            "unsupported SVG attributes or namespace on {}",
            node.tag_name().name()
        ));
    }
    Ok(())
}

fn motif(
    node: Node<'_, '_>,
    inherited: &Paint,
    outer: Transform,
    viewport: (f64, f64),
    depth: usize,
    art: &mut Vec<Layer>,
) -> Result<(), String> {
    if depth > 8 {
        return Err("SVG pattern artwork is too deeply nested".into());
    }
    for child in element_children(node) {
        let tag = child.tag_name().name();
        if child.tag_name().namespace() != node.tag_name().namespace()
            || child.attribute("filter").is_some()
        {
            return Err("foreign XML or filters in SVG patterns are unsupported".into());
        }
        let paint = Paint::for_node(child, inherited)?;
        if tag == "g" {
            super::validate_attributes(child, tag, super::ImportMode::Artwork)?;
            if child.attribute("clip-path").is_some()
                || paint.opacity != 1.0
                || !paint.blend.is_normal()
            {
                return Err("SVG pattern groups require ordinary opacity and blending".into());
            }
            let transform = child
                .attribute("transform")
                .map(parse_transform)
                .transpose()?
                .unwrap_or(Transform::IDENTITY);
            motif(
                child,
                &paint,
                outer.compose(transform)?,
                viewport,
                depth + 1,
                art,
            )?;
        } else if is_shape(tag) {
            if art.len() >= 24 {
                return Err("too many SVG pattern motifs".into());
            }
            let (mut layer, local) = load_shape(
                child,
                format!("motif-{}", art.len() + 1),
                &paint,
                viewport,
                super::ImportMode::Artwork,
                None,
            )?;
            let mut transform = outer.compose(local)?;
            transform.preserve_matrix();
            transform.apply_to_layer(&mut layer)?;
            art.push(layer);
        } else {
            return Err(format!("unsupported SVG pattern artwork <{tag}>"));
        }
    }
    Ok(())
}

fn parse_filter(node: Node<'_, '_>) -> Result<Filter, String> {
    attributes(
        node,
        &[
            "id",
            "filterUnits",
            "x",
            "y",
            "width",
            "height",
            "color-interpolation-filters",
        ],
    )?;
    if node.attribute("filterUnits") != Some("userSpaceOnUse")
        || node.attribute("color-interpolation-filters") != Some("sRGB")
    {
        return Err("editable SVG filters require a user-space Liris blur or shadow recipe".into());
    }
    let bounds = [
        number(node, "x", None)?,
        number(node, "y", None)?,
        number(node, "width", None)?,
        number(node, "height", None)?,
    ];
    let parts = element_children(node).collect::<Vec<_>>();
    let mut effects = Vec::new();
    let mut cursor = 0;
    let mut input = "SourceGraphic".to_owned();
    while let Some(part) = parts.get(cursor).copied() {
        if effects.len() >= MAX_DRAW_EFFECTS
            || !part.has_tag_name("feGaussianBlur")
            || element_children(part).next().is_some()
        {
            return Err("unsupported SVG filter primitive or effect count".into());
        }
        attributes(
            part,
            &[
                "in",
                "stdDeviation",
                "color-interpolation-filters",
                "result",
            ],
        )?;
        let radius = 2.0 * number(part, "stdDeviation", None)?;
        let index = effects.len();
        let output = format!("out{index}");
        let kind = if part.attribute("result") == Some(output.as_str())
            && part.attribute("in") == Some(&input)
        {
            cursor += 1;
            let linear = match part.attribute("color-interpolation-filters") {
                Some("sRGB") => false,
                Some("linearRGB") => true,
                _ => return Err("unsupported SVG blur interpolation".into()),
            };
            EffectKind::GaussianBlur { radius, linear }
        } else if let Some([_, offset, flood, composite, merge]) = parts.get(cursor..cursor + 5) {
            let labels = [
                format!("blur{index}"),
                format!("shadow{index}"),
                format!("color{index}"),
                format!("paint{index}"),
            ];
            let merge_nodes = element_children(*merge).collect::<Vec<_>>();
            attributes(*offset, &["in", "dx", "dy", "result"])?;
            attributes(*flood, &["flood-color", "flood-opacity", "result"])?;
            attributes(*composite, &["in", "in2", "operator", "result"])?;
            attributes(*merge, &["result"])?;
            for item in &merge_nodes {
                attributes(*item, &["in"])?;
            }
            if part.attribute("result") != Some(&labels[0])
                || part.attribute("in") != Some(if index == 0 { "SourceAlpha" } else { &input })
                || part.attribute("color-interpolation-filters").is_some()
                || !offset.has_tag_name("feOffset")
                || offset.attribute("in") != Some(&labels[0])
                || offset.attribute("result") != Some(&labels[1])
                || !flood.has_tag_name("feFlood")
                || flood.attribute("result") != Some(&labels[2])
                || !composite.has_tag_name("feComposite")
                || composite.attribute("operator") != Some("in")
                || composite.attribute("in") != Some(&labels[2])
                || composite.attribute("in2") != Some(&labels[1])
                || composite.attribute("result") != Some(&labels[3])
                || !merge.has_tag_name("feMerge")
                || merge.attribute("result") != Some(&output)
                || merge_nodes.len() != 2
                || !merge_nodes.iter().all(|node| {
                    node.has_tag_name("feMergeNode") && element_children(*node).next().is_none()
                })
                || merge_nodes[0].attribute("in") != Some(&labels[3])
                || merge_nodes[1].attribute("in") != Some(&input)
                || [offset, flood, composite]
                    .into_iter()
                    .any(|node| element_children(*node).next().is_some())
            {
                return Err("unsupported SVG drop shadow recipe".into());
            }
            cursor += 5;
            EffectKind::DropShadow {
                x: number(*offset, "dx", None)?,
                y: number(*offset, "dy", None)?,
                blur: radius,
                color: flood.attribute("flood-color").unwrap_or("").into(),
                opacity: number(*flood, "flood-opacity", None)?,
            }
        } else {
            return Err("unsupported SVG blur or shadow recipe".into());
        };
        let effect = LiveEffect {
            enabled: true,
            kind,
        };
        effect.validate()?;
        effects.push(effect);
        input = output;
    }
    if effects.is_empty() {
        return Err("SVG filter has no supported primitives".into());
    }
    Ok(Filter { bounds, effects })
}
