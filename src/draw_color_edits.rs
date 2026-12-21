use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{
    Document, Layer, Shape, draw_similar,
    groups::{Hierarchy, Node},
    valid_hex_paint,
};

mod blend;

const MAX_TARGETS: usize = 128;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum ColorOperation {
    Balance {
        red: f64,
        green: f64,
        blue: f64,
    },
    Saturate {
        intensity: f64,
    },
    Invert,
    Grayscale,
    Blend {
        direction: blend::Direction,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        expand_groups: bool,
    },
}

impl ColorOperation {
    fn validate(self) -> Result<(), String> {
        let valid = |value: f64| (-100.0..=100.0).contains(&value);
        let supported = match self {
            Self::Balance { red, green, blue } => [red, green, blue].into_iter().all(valid),
            Self::Saturate { intensity } => valid(intensity),
            _ => true,
        };
        if !supported {
            return Err("Color percentages must be in −100 through 100".into());
        }
        Ok(())
    }

    fn convert(self, rgb: [u8; 3]) -> [u8; 3] {
        let byte = |value: f64| value.clamp(0.0, 255.0).round() as u8;
        match self {
            Self::Blend { .. } => rgb,
            Self::Balance { red, green, blue } => std::array::from_fn(|i| {
                byte(f64::from(rgb[i]) + [red, green, blue][i] * 255.0 / 100.0)
            }),
            Self::Saturate { intensity } => {
                let high = f64::from(*rgb.iter().max().expect("RGB channels"));
                let range = high - f64::from(*rgb.iter().min().expect("RGB channels"));
                if range == 0.0 {
                    return rgb;
                }
                let multiplier = (1.0 + intensity / 100.0).min(high / range);
                rgb.map(|channel| byte(high - (high - f64::from(channel)) * multiplier))
            }
            Self::Invert => rgb.map(|channel| 255 - channel),
            Self::Grayscale => {
                let [red, green, blue] = rgb.map(u32::from);
                [((299 * red + 587 * green + 114 * blue + 500) / 1000) as u8; 3]
            }
        }
    }
}

/// A bounded edit to the literal paints of explicitly chosen Draw objects.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DrawColorEdit {
    ids: Vec<String>,
    fill: bool,
    stroke: bool,
    operation: ColorOperation,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Paint {
    Fill,
    Stroke,
}

#[derive(Serialize)]
pub struct DrawColorReview {
    rows: Vec<ColorRow>,
    changed_paints: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    blend: Option<blend::Order>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    expanded_groups: Vec<blend::expansion::GroupReview>,
}

#[derive(Serialize)]
struct ColorRow {
    id: String,
    paint: Paint,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<String>,
}

fn parse_rgb(paint: &str) -> [u8; 3] {
    let hex = &paint[1..];
    if hex.len() == 3 {
        std::array::from_fn(|i| {
            u8::from_str_radix(&hex[i..i + 1], 16).expect("validated paint") * 17
        })
    } else {
        std::array::from_fn(|i| {
            u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("validated paint")
        })
    }
}

fn format_rgb([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

impl Paint {
    fn solid(self, layer: &Layer) -> Result<&str, &'static str> {
        let value = match self {
            Self::Fill if layer.gradient.is_some() => return Err("gradient"),
            Self::Fill if layer.pattern.is_some() => return Err("pattern"),
            Self::Fill if layer.fill_token.is_some() => return Err("linked-color"),
            Self::Fill => &layer.fill,
            Self::Stroke if layer.stroke_token.is_some() => return Err("linked-color"),
            Self::Stroke if layer.stroke_width == 0.0 => return Err("empty-paint"),
            Self::Stroke => &layer.stroke,
        };
        if value == "none" {
            return Err("empty-paint");
        }
        if !valid_hex_paint(value) {
            return Err("unsupported-paint");
        }
        Ok(value)
    }
}

fn protected(
    doc: &Document,
    tree: &Hierarchy<'_>,
    component_nodes: &HashSet<&str>,
    layer: &Layer,
) -> Option<&'static str> {
    if let Some(reason) = draw_similar::ineligible_layer(doc, tree, layer)
        .or_else(|| draw_similar::private_layer(doc, tree, layer))
    {
        return Some(reason);
    }
    if !layer.effects.is_empty()
        || layer.envelope.is_some()
        || layer.keyframes.iter().any(|key| key.shape.is_some())
    {
        return Some("special-appearance");
    }
    if matches!(layer.kind, Shape::Raster)
        || layer.typography.is_some()
        || layer.adjustment.is_some()
    {
        return Some("unsupported-object");
    }
    let mut id = layer.id.as_str();
    loop {
        if doc.component_incompatible_compound_node(id) {
            return Some("compound");
        }
        if component_nodes.contains(id) {
            return Some("component");
        }
        let Some(&parent) = tree.parents.get(id) else {
            break;
        };
        let group = &doc.groups[parent];
        if group.object_blend.is_some() {
            return Some("live-blend");
        }
        id = &group.id;
    }
    None
}

impl Document {
    /// Review exact before/after sRGB paints, and the reason for each skipped paint.
    pub fn preview_draw_color_edit(&self, edit: &DrawColorEdit) -> Result<DrawColorReview, String> {
        if !edit.fill && !edit.stroke {
            return Err("Choose fills, strokes or both".into());
        }
        if !(1..=MAX_TARGETS).contains(&edit.ids.len()) {
            return Err(format!(
                "Choose between 1 and {MAX_TARGETS} distinct Draw objects"
            ));
        }
        let blend_direction = match edit.operation {
            ColorOperation::Blend {
                direction,
                expand_groups,
            } => {
                if !edit.fill || edit.stroke {
                    return Err(
                        "Color blending uses fills only. Choose fill true and stroke false".into(),
                    );
                }
                Some((direction, expand_groups))
            }
            _ => None,
        };
        edit.operation.validate()?;
        let tree = Hierarchy::new(self)?;
        let components = self
            .components
            .variant_nodes()
            .chain(self.components.replica_nodes())
            .collect();
        let requested: Vec<_> = edit
            .ids
            .iter()
            .map(|id| self.resolve_selection(id))
            .collect::<Result<_, _>>()?;
        if requested.iter().collect::<HashSet<_>>().len() != requested.len() {
            return Err("Choose distinct Draw object IDs".into());
        }
        let (targets, expanded_groups) = if blend_direction.is_some_and(|(_, expand)| expand) {
            let expanded = blend::expansion::expand(self, &tree, &components, &requested)?;
            (expanded.leaves, expanded.groups)
        } else {
            (
                requested.into_iter().map(str::to_owned).collect(),
                Vec::new(),
            )
        };
        let mut rows = Vec::new();
        for id in targets.iter().map(String::as_str) {
            let node = tree
                .nodes
                .get(id)
                .ok_or_else(|| format!("Unknown Draw object {id:?}"))?;
            let layer = match *node {
                Node::Layer(index) => {
                    let layer = &self.layers[index];
                    match protected(self, &tree, &components, layer) {
                        Some(reason) => Err(reason),
                        None => Ok(layer),
                    }
                }
                Node::Group(_) => Err("group"),
            };
            for paint in [
                edit.fill.then_some(Paint::Fill),
                edit.stroke.then_some(Paint::Stroke),
            ]
            .into_iter()
            .flatten()
            {
                let mut row = ColorRow {
                    id: id.into(),
                    paint,
                    status: "unchanged",
                    before: None,
                    after: None,
                };
                match layer.and_then(|layer| paint.solid(layer)) {
                    Ok(value) => {
                        let before = parse_rgb(value);
                        let after = edit.operation.convert(before);
                        row.before = Some(value.to_owned());
                        if before == after {
                            row.after = row.before.clone();
                        } else {
                            row.status = "changed";
                            row.after = Some(format_rgb(after));
                        }
                    }
                    Err(reason) => row.status = reason,
                }
                rows.push(row);
            }
        }
        let blend = blend_direction
            .map(|(direction, _)| blend::review(self, &tree, direction, &mut rows))
            .transpose()?;
        let changed_paints = rows.iter().filter(|row| row.status == "changed").count();
        Ok(DrawColorReview {
            rows,
            changed_paints,
            blend,
            expanded_groups,
        })
    }

    pub(super) fn edit_draw_colors(&mut self, edit: &DrawColorEdit) -> Result<(), String> {
        let reviewed = self.preview_draw_color_edit(edit)?;
        if let Some(reason) = reviewed.blend.as_ref().and_then(blend::Order::reason) {
            return Err(reason.into());
        }
        if reviewed.changed_paints == 0 {
            return Err("No eligible paints would change".into());
        }
        for row in reviewed
            .rows
            .into_iter()
            .filter(|row| row.status == "changed")
        {
            let index = self.layer_index(&row.id)?;
            let layer = &mut self.layers[index];
            let paint = row.after.expect("reviewed replacement paint");
            match row.paint {
                Paint::Fill => layer.fill = paint,
                Paint::Stroke => layer.stroke = paint,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_measured_rgb_examples() {
        for (operation, expected) in [
            (
                ColorOperation::Balance {
                    red: 21.0,
                    green: -13.0,
                    blue: 4.0,
                },
                [255, 31, 58],
            ),
            (ColorOperation::Saturate { intensity: 31.0 }, [208, 21, 0]),
            (
                ColorOperation::Saturate { intensity: -31.0 },
                [208, 109, 98],
            ),
            (ColorOperation::Grayscale, [105; 3]),
            (ColorOperation::Invert, [47, 191, 207]),
        ] {
            assert_eq!(operation.convert([208, 64, 48]), expected);
        }
        assert_eq!(ColorOperation::Grayscale.convert([0, 255, 0]), [150; 3]);
        assert_eq!(
            ColorOperation::Saturate { intensity: 100.0 }.convert([128; 3]),
            [128; 3]
        );
    }

    #[test]
    fn plans_independent_paints_and_leaves_protected_art_and_opacity_intact() {
        let mut doc = Document::new(96, 72).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"badge","x":0,"y":0,"width":20,"height":20,"fill":"#abc","stroke":"#482c1a","stroke_width":2,"opacity":0.45}),
            json!({"op":"create","kind":"ellipse","id":"locked","x":30,"y":0,"width":20,"height":20,"fill":"#224466"}),
            json!({"op":"create","kind":"rectangle","id":"linked","x":60,"y":0,"width":20,"height":20,"fill":"#224466","stroke":"#000","stroke_width":2}),
            json!({"op":"add_color","id":"navy","name":"Navy","value":"#224466"}),
            json!({"op":"bind_color","id":"linked","field":"fill","token":"navy"}),
            json!({"op":"set","id":"locked","locked":true}),
        ]).unwrap();
        let original = doc.inspect();
        let change = json!({"op":"edit_draw_colors","edit":{"ids":["badge","linked","locked"],"fill":true,"stroke":true,"operation":{"kind":"invert"}}});
        let review = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(review["changed_paints"], 3);
        assert_eq!(review["rows"][0]["after"], "#554433");
        assert_eq!(review["rows"][2]["status"], "linked-color");
        assert_eq!(review["rows"][4]["status"], "locked");
        assert_eq!(original, doc.inspect());
        doc.edit(&[change]).unwrap();
        assert_eq!(&doc.layers[0].stroke, "#b7d3e5");
        assert_eq!(doc.layers[0].opacity, 0.45);
        assert_eq!(doc.layers[2].fill_token.as_deref(), Some("navy"));
        assert_eq!(doc.inspect()["layers"][1], original["layers"][1]);

        let saved = doc.inspect();
        let noop = json!({"op":"edit_draw_colors","edit":{"ids":["locked"],"fill":true,"stroke":false,"operation":{"kind":"invert"}}});
        assert_eq!(doc.preview_edit(noop.clone()).unwrap()["changed_paints"], 0);
        assert!(
            doc.edit(&[noop])
                .unwrap_err()
                .to_string()
                .contains("No eligible")
        );
        assert_eq!(doc.inspect(), saved);
    }
}
