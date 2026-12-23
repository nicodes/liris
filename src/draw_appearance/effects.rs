use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};

use serde::{Deserialize, Serialize};

use crate::{Document, Layer, Shape, bounds::layer_extent, groups::Matrix, valid_hex_paint};

pub const MAX_DRAW_EFFECTS: usize = 6;
const MAX_RADIUS: f64 = 128.0;
const MAX_OFFSET: f64 = 512.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct LiveEffect {
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub(crate) enabled: bool,
    #[serde(flatten)]
    pub(crate) kind: EffectKind,
}

fn enabled() -> bool {
    true
}
fn is_enabled(value: &bool) -> bool {
    *value
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum EffectKind {
    DropShadow {
        x: f64,
        y: f64,
        blur: f64,
        color: String,
        opacity: f64,
    },
    GaussianBlur {
        radius: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        linear: bool,
    },
}

impl LiveEffect {
    pub(crate) fn validate(&self) -> Result<(), String> {
        match &self.kind {
            EffectKind::DropShadow {
                x,
                y,
                blur,
                color,
                opacity,
            } => {
                if !(-MAX_OFFSET..=MAX_OFFSET).contains(x)
                    || !(-MAX_OFFSET..=MAX_OFFSET).contains(y)
                    || !(0.0..=MAX_RADIUS).contains(blur)
                    || !(0.0..=1.0).contains(opacity)
                    || !valid_hex_paint(color)
                {
                    return Err("drop shadow requires offsets from −512 to 512, blur from 0 to 128, hex color and opacity from 0 to 1".into());
                }
            }
            EffectKind::GaussianBlur { radius, .. } if !(0.0..=MAX_RADIUS).contains(radius) => {
                return Err("Gaussian blur radius must be from 0 to 128".into());
            }
            EffectKind::GaussianBlur { .. } => {}
        }
        Ok(())
    }

    fn margin(&self) -> [f64; 2] {
        match self.kind {
            EffectKind::DropShadow { x, y, blur, .. } => {
                [x.abs() + 1.5 * blur, y.abs() + 1.5 * blur]
            }
            EffectKind::GaussianBlur { radius, .. } => [1.5 * radius; 2],
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FilterBounds {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl Layer {
    pub(crate) fn validate_live_effects(&self) -> Result<(), String> {
        if self.effects.len() > MAX_DRAW_EFFECTS {
            return Err(format!(
                "a layer supports at most {MAX_DRAW_EFFECTS} live effects"
            ));
        }
        if self.effects.is_empty() {
            return Ok(());
        }
        if matches!(self.kind, Shape::Raster) || self.instance.is_some() || !self.blend.is_normal()
        {
            return Err(
                "Draw live effects require vector artwork with normal object blending".into(),
            );
        }
        for effect in &self.effects {
            effect.validate()?;
        }
        if self.effects.iter().any(|effect| effect.enabled) {
            self.filter_bounds()?;
        }
        Ok(())
    }

    pub(crate) fn filter_bounds(&self) -> Result<FilterBounds, String> {
        let extent = layer_extent(self, Matrix::IDENTITY)?;
        let stroke = if self.stroke == "none" {
            0.0
        } else {
            let [a, b, c, d, _, _] = self.transform.unwrap_or(Matrix::IDENTITY).0;
            self.stroke_width * self.ink_reach() * a.hypot(b).max(c.hypot(d))
        };
        let margin = self
            .effects
            .iter()
            .filter(|effect| effect.enabled)
            .map(LiveEffect::margin)
            .fold([stroke + 2.0; 2], |before, next| {
                [before[0] + next[0], before[1] + next[1]]
            });
        let [x, y] = [extent.min[0] - margin[0], extent.min[1] - margin[1]];
        let width = extent.max[0] - extent.min[0] + 2.0 * margin[0];
        let height = extent.max[1] - extent.min[1] + 2.0 * margin[1];
        if ![x, y, width, height].into_iter().all(f64::is_finite)
            || !(0.0..=8192.0).contains(&width)
            || !(0.0..=8192.0).contains(&height)
            || width * height > 16_777_216.0
        {
            return Err("Draw live effect bounds exceed the supported vector surface size".into());
        }
        Ok(FilterBounds {
            x,
            y,
            width,
            height,
        })
    }
}

impl Document {
    pub(super) fn effect_layer(&mut self, id: &str) -> Result<&mut Layer, String> {
        let index = self.unlocked_index(id)?;
        Ok(&mut self.layers[index])
    }

    pub(crate) fn write_effect_defs(
        &self,
        output: &mut String,
        visible: &HashSet<&str>,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut bindings = BTreeMap::new();
        let used_ids = self
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .chain(self.groups.iter().map(|group| group.id.as_str()))
            .collect::<HashSet<_>>();
        for layer in self
            .layers
            .iter()
            .filter(|layer| visible.contains(layer.id.as_str()))
        {
            let active = layer
                .effects
                .iter()
                .filter(|effect| effect.enabled)
                .collect::<Vec<_>>();
            if active.is_empty() {
                continue;
            }
            if bindings.is_empty() {
                output.push_str("  <defs>\n");
            }
            let mut id = format!("_liris_filter_{}", bindings.len());
            while used_ids.contains(id.as_str()) {
                id.push('_');
            }
            let span = layer.filter_bounds()?;
            write_filter(output, &id, span, &active);
            bindings.insert(layer.id.clone(), id);
        }
        if !bindings.is_empty() {
            output.push_str("  </defs>\n");
        }
        Ok(bindings)
    }
}

fn write_filter(out: &mut String, id: &str, span: FilterBounds, effects: &[&LiveEffect]) {
    let FilterBounds {
        x,
        y,
        width,
        height,
    } = span;
    writeln!(out,
        "    <filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" color-interpolation-filters=\"sRGB\">"
    ).unwrap();
    let mut input = "SourceGraphic".to_owned();
    for (index, effect) in effects.iter().enumerate() {
        let result = format!("out{index}");
        match &effect.kind {
            EffectKind::GaussianBlur { radius, linear } => {
                let color = if *linear { "linearRGB" } else { "sRGB" };
                writeln!(out,"      <feGaussianBlur in=\"{input}\" stdDeviation=\"{}\" color-interpolation-filters=\"{color}\" result=\"{result}\"/>",radius/2.0).unwrap();
            }
            EffectKind::DropShadow {
                x,
                y,
                blur,
                color,
                opacity,
            } => {
                writeln!(
                    out,
                    "      <feGaussianBlur in=\"{}\" stdDeviation=\"{}\" result=\"blur{index}\"/>",
                    if index == 0 { "SourceAlpha" } else { &input },
                    blur / 2.0
                )
                .unwrap();
                writeln!(out,"      <feOffset in=\"blur{index}\" dx=\"{x}\" dy=\"{y}\" result=\"shadow{index}\"/>").unwrap();
                writeln!(out,"      <feFlood flood-color=\"{color}\" flood-opacity=\"{opacity}\" result=\"color{index}\"/>").unwrap();
                writeln!(out,"      <feComposite in=\"color{index}\" in2=\"shadow{index}\" operator=\"in\" result=\"paint{index}\"/>").unwrap();
                writeln!(out,"      <feMerge result=\"{result}\"><feMergeNode in=\"paint{index}\"/><feMergeNode in=\"{input}\"/></feMerge>").unwrap();
            }
        }
        input = result;
    }
    out.push_str("    </filter>\n");
}
