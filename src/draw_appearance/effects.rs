use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};

use serde::{Deserialize, Serialize};

use crate::{
    Blend, Document, Layer,
    bounds::{fit::fit_extent, layer_extent},
    gradient::SvgPaintIds,
    groups::{Hierarchy, Matrix, Node},
    valid_hex_paint,
};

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
    /// A round border around everything that is drawn.
    Outline {
        width: f64,
        color: String,
        #[serde(default = "opaque", skip_serializing_if = "is_opaque")]
        opacity: f64,
    },
}

fn opaque() -> f64 {
    1.0
}
fn is_opaque(value: &f64) -> bool {
    *value == 1.0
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
            EffectKind::Outline {
                width,
                color,
                opacity,
            } => {
                if !(0.0..=MAX_RADIUS).contains(width)
                    || !(0.0..=1.0).contains(opacity)
                    || !valid_hex_paint(color)
                {
                    return Err(
                        "outline requires a width from 0 to 128, hex color and opacity from 0 to 1"
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn margin(&self) -> [f64; 2] {
        match self.kind {
            EffectKind::DropShadow { x, y, blur, .. } => {
                [x.abs() + 1.5 * blur, y.abs() + 1.5 * blur]
            }
            EffectKind::GaussianBlur { radius, .. } => [1.5 * radius; 2],
            EffectKind::Outline { width, .. } => [width; 2],
        }
    }

    /// Surfaces of the size of the filter region that one pass needs, as a cost.
    pub(super) fn work(&self) -> u64 {
        match self.kind {
            EffectKind::Outline { .. } => 2,
            _ => 1,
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

/// A layer or group, its effects and the area that its filter covers.
pub(super) type EffectRegion<'a> = (&'a str, &'a [LiveEffect], FilterBounds);

/// The distance that the enabled effects can paint outside their artwork.
fn margin(effects: &[LiveEffect]) -> [f64; 2] {
    effects
        .iter()
        .filter(|effect| effect.enabled)
        .map(LiveEffect::margin)
        .fold([0.0; 2], |before, next| {
            [before[0] + next[0], before[1] + next[1]]
        })
}

pub(crate) fn validate_effects(effects: &[LiveEffect]) -> Result<(), String> {
    if effects.len() > MAX_DRAW_EFFECTS {
        return Err(format!(
            "a layer or group supports at most {MAX_DRAW_EFFECTS} live effects"
        ));
    }
    effects.iter().try_for_each(LiveEffect::validate)
}

impl Layer {
    pub(crate) fn validate_live_effects(&self) -> Result<(), String> {
        if self.effects.is_empty() {
            return Ok(());
        }
        if self.adjustment.is_some() {
            return Err("an adjustment draws nothing of its own and has no live effects".into());
        }
        validate_effects(&self.effects)?;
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
        let margin = margin(&self.effects).map(|margin| margin + stroke + 2.0);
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
    pub(super) fn live_effects(&self, id: &str) -> Result<&Vec<LiveEffect>, String> {
        let id = self.effect_owner(id);
        if let Some(group) = self.groups.iter().find(|group| group.id == id) {
            return Ok(&group.effects);
        }
        Ok(&self.layers[self.layer_index(id)?].effects)
    }

    pub(super) fn live_effects_mut(&mut self, id: &str) -> Result<&mut Vec<LiveEffect>, String> {
        let owner = self.effect_owner(id).to_owned();
        let id = owner.as_str();
        if let Some(index) = self.groups.iter().position(|group| group.id == id) {
            Hierarchy::new(self)?.unlocked(self, id)?;
            return Ok(&mut self.groups[index].effects);
        }
        let index = self.unlocked_index(id)?;
        Ok(&mut self.layers[index].effects)
    }

    /// Each visible layer and group with an enabled effect, and the area that its filter covers
    /// in the coordinates of its parent.
    pub(super) fn effect_regions(
        &self,
        visible: impl Fn(&str) -> bool,
    ) -> Result<Vec<EffectRegion<'_>>, String> {
        let active = |effects: &[LiveEffect]| effects.iter().any(|effect| effect.enabled);
        let mut regions = Vec::new();
        for layer in &self.layers {
            if active(&layer.effects) && visible(&layer.id) {
                regions.push((
                    layer.id.as_str(),
                    layer.effects.as_slice(),
                    layer.filter_bounds()?,
                ));
            }
        }
        if self.groups.iter().all(|group| !active(&group.effects)) {
            return Ok(regions);
        }
        let hierarchy = Hierarchy::new(self)?;
        for (index, group) in self.groups.iter().enumerate() {
            if !active(&group.effects) || !visible(&group.id) {
                continue;
            }
            let node = Node::Group(index);
            let Some(extent) = fit_extent(self, &hierarchy, node, Matrix::IDENTITY, true)? else {
                continue;
            };
            let spill = self.effect_spill(&hierarchy, node) + 2.0;
            let [x, y] = extent.min.map(|value| value - spill);
            let [right, bottom] = extent.max.map(|value| value + spill);
            let bounds = FilterBounds {
                x,
                y,
                width: right - x,
                height: bottom - y,
            };
            if ![x, y, bounds.width, bounds.height]
                .into_iter()
                .all(f64::is_finite)
            {
                return Err(format!(
                    "effects of {:?} exceed the numeric range",
                    group.id
                ));
            }
            regions.push((group.id.as_str(), group.effects.as_slice(), bounds));
        }
        Ok(regions)
    }

    /// The farthest that effects inside and on a node paint outside its artwork.
    fn effect_spill(&self, hierarchy: &Hierarchy<'_>, node: Node) -> f64 {
        let own = |effects: &[LiveEffect]| {
            let [x, y] = margin(effects);
            x.max(y)
        };
        match node {
            Node::Layer(index) => own(&self.layers[index].effects),
            Node::Group(index) => {
                let group = &self.groups[index];
                let [a, b, c, d, ..] = group.transform.0;
                let inside = group
                    .members
                    .iter()
                    .map(|member| self.effect_spill(hierarchy, hierarchy.nodes[member.as_str()]))
                    .fold(0.0, f64::max);
                own(&group.effects) + inside * (a.hypot(b) + c.hypot(d))
            }
        }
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
        for (owner, effects, span) in self.effect_regions(|id| visible.contains(id))? {
            if bindings.is_empty() {
                output.push_str("  <defs>\n");
            }
            let mut id = format!("_liris_filter_{}", bindings.len());
            while used_ids.contains(id.as_str()) {
                id.push('_');
            }
            write_filter(output, &id, span, effects);
            bindings.insert(owner.to_owned(), id);
        }
        if !bindings.is_empty() {
            output.push_str("  </defs>\n");
        }
        Ok(bindings)
    }
}

impl SvgPaintIds {
    /// Opens the wrapper that filters a node. The node blends with the artwork below it through
    /// the wrapper, because a filter isolates its content.
    pub(crate) fn open_effects(&self, output: &mut String, owner: &str, blend: &Blend) {
        if let Some(id) = self.effects.get(owner) {
            write!(output, "  <g filter=\"url(#{id})\"")
                .expect("writing to a String is infallible");
            blend.write_layer(output);
            output.push_str(">\n");
        }
    }

    pub(crate) fn close_effects(&self, output: &mut String, owner: &str) {
        if self.effects.contains_key(owner) {
            output.push_str("  </g>\n");
        }
    }
}

/// Radii of the boxes whose union is close to a disc. Their corners lie on its edge.
fn disc(radius: f64) -> impl Iterator<Item = [f64; 2]> {
    let count = (2.0 + radius.sqrt() * 1.5).ceil().min(12.0) as u32;
    (0..count).map(move |index| {
        let angle = (f64::from(index) + 0.5) / f64::from(count) * std::f64::consts::FRAC_PI_2;
        [angle.cos(), angle.sin()].map(|part| (part * radius * 1000.0).round() / 1000.0)
    })
}

pub(crate) fn write_filter(out: &mut String, id: &str, span: FilterBounds, effects: &[LiveEffect]) {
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
    let effects = effects.iter().filter(|effect| effect.enabled);
    for (index, effect) in effects.enumerate() {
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
            EffectKind::Outline {
                width,
                color,
                opacity,
            } => {
                let count = disc(*width)
                    .enumerate()
                    .map(|(step, [x, y])| {
                        writeln!(out,"      <feMorphology in=\"{input}\" operator=\"dilate\" radius=\"{x} {y}\" result=\"grow{index}-{step}\"/>").unwrap();
                    })
                    .count();
                write!(out, "      <feMerge result=\"edge{index}\">").unwrap();
                for step in 0..count {
                    write!(out, "<feMergeNode in=\"grow{index}-{step}\"/>").unwrap();
                }
                out.push_str("</feMerge>\n");
                // The boxes leave steps of one pixel at sharp corners.
                writeln!(out,"      <feGaussianBlur in=\"edge{index}\" stdDeviation=\"0.6\" result=\"soft{index}\"/>").unwrap();
                writeln!(out,"      <feComponentTransfer in=\"soft{index}\" result=\"mask{index}\"><feFuncA type=\"linear\" slope=\"2\" intercept=\"-0.5\"/></feComponentTransfer>").unwrap();
                writeln!(out,"      <feFlood flood-color=\"{color}\" flood-opacity=\"{opacity}\" data-liris-outline=\"{width}\" result=\"color{index}\"/>").unwrap();
                writeln!(out,"      <feComposite in=\"color{index}\" in2=\"mask{index}\" operator=\"in\" result=\"paint{index}\"/>").unwrap();
                writeln!(out,"      <feMerge result=\"{result}\"><feMergeNode in=\"paint{index}\"/><feMergeNode in=\"{input}\"/></feMerge>").unwrap();
            }
        }
        input = result;
    }
    out.push_str("    </filter>\n");
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::Pixmap;
    use serde_json::{Value, json};

    use super::*;

    fn effect(id: &str, effect: Value) -> Value {
        json!({"op":"appearance","edit":{"action":"add_effect","id":id,"effect":effect}})
    }

    fn drawing(changes: &[Value]) -> Document {
        let mut document = Document::new(200, 200).unwrap();
        document
            .edit(&[
                json!({"op":"create","kind":"ellipse","id":"left","x":40,"y":60,"width":60,"height":60,"fill":"#c63"}),
                json!({"op":"create","kind":"ellipse","id":"right","x":90,"y":60,"width":60,"height":60,"fill":"#36c"}),
                json!({"op":"group","id":"pair","members":["left","right"]}),
            ])
            .unwrap();
        document.edit(changes).unwrap();
        document
    }

    fn pixels(document: &Document, scale: u32) -> Pixmap {
        Pixmap::decode_png(&document.render_png(None, scale, None).unwrap()).unwrap()
    }

    fn color(image: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let pixel = image.pixel(x, y).unwrap().demultiply();
        [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
    }

    #[test]
    fn an_outline_is_round_and_goes_around_the_whole_group() {
        let outline = json!({"kind":"outline","width":16,"color":"#112233"});
        let document = drawing(&[effect("pair", outline)]);
        for scale in [1, 2] {
            let image = pixels(&document, scale);
            for step in 0..32 {
                // Left half of the left circle, center (70, 90) and radius 30.
                let angle = std::f64::consts::PI * (0.5 + f64::from(step) / 32.0);
                let at = |radius: f64| {
                    let place = |center: f64, part: f64| {
                        ((center + radius * part) * f64::from(scale)) as u32
                    };
                    color(&image, place(70.0, angle.cos()), place(90.0, angle.sin()))
                };
                assert_eq!(at(38.0), [0x11, 0x22, 0x33, 255], "{angle}");
                assert_eq!(at(44.5), [0x11, 0x22, 0x33, 255], "{angle}");
                assert_eq!(at(48.0)[3], 0, "{angle}");
            }
            // The place where the circles overlap shows no outline.
            assert_eq!(
                color(&image, 85 * scale, 90 * scale),
                [0xcc, 0x66, 0x33, 255]
            );
            assert_eq!(
                color(&image, 95 * scale, 90 * scale),
                [0x33, 0x66, 0xcc, 255]
            );
        }
    }

    #[test]
    fn effects_follow_groups_blends_and_nesting() {
        let shadow = json!({"kind":"drop-shadow","x":0,"y":40,"blur":0,"color":"#000","opacity":1});
        let mut document = drawing(&[effect("pair", shadow.clone())]);
        assert_eq!(color(&pixels(&document, 1), 95, 140), [0, 0, 0, 255]);
        document
            .edit(&[
                json!({"op":"create","kind":"rectangle","id":"paper","x":0,"y":0,"width":200,"height":200,"fill":"#ff0000"}),
                json!({"op":"reorder","id":"paper","index":0}),
                json!({"op":"set","id":"pair","blend":"multiply"}),
                effect("left", json!({"kind":"outline","width":4,"color":"#fff"})),
            ])
            .unwrap();
        // The group multiplies with the paper below it, although a filter isolates the group.
        assert_eq!(color(&pixels(&document, 1), 120, 90), [0x33, 0, 0, 255]);
        let svg = document.svg().unwrap();
        let reopened = Document::from_svg(&svg).unwrap();
        assert_eq!(pixels(&reopened, 1), pixels(&document, 1));
        let count = |id: &str| reopened.live_effects(id).unwrap().len();
        assert_eq!((count("pair"), count("left")), (1, 1));
        let foreign = svg.replacen("operator=\"dilate\"", "operator=\"erode\"", 1);
        assert!(
            Document::from_svg(&foreign)
                .unwrap_err()
                .contains("unsupported SVG filter")
        );
        let mut saved = serde_json::to_value(&document).unwrap();
        saved["groups"][0]["effects"][0]["blur"] = json!(900);
        let broken = serde_json::from_value::<Document>(saved).unwrap_err();
        assert!(broken.to_string().contains("drop shadow"), "{broken}");
        assert!(document.export_vector_pdf(None, false).is_err());
    }
}
