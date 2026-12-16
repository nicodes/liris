use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};

use serde::{Deserialize, Serialize};

use super::{Document, Matrix, present};

/// Maximum number of stops in one editable gradient.
pub const MAX_GRADIENT_STOPS: usize = 64;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Units {
    #[default]
    ObjectBoundingBox,
    UserSpaceOnUse,
}

impl Units {
    fn is_default(&self) -> bool {
        *self == Self::ObjectBoundingBox
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Spread {
    #[default]
    Pad,
    Repeat,
    Reflect,
}

impl Spread {
    fn is_default(&self) -> bool {
        *self == Self::Pad
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stop {
    pub(super) offset: f64,
    pub(super) color: String,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub(super) opacity: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) midpoint: Option<f64>,
}

pub const MAX_GRADIENT_REPEATS: u16 = 100;

fn one_repeat() -> u16 {
    1
}
fn is_one_repeat(value: &u16) -> bool {
    *value == 1
}

fn one() -> f64 {
    1.0
}
fn half() -> f64 {
    0.5
}
fn is_one(value: &f64) -> bool {
    *value == 1.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Gradient {
    Linear {
        #[serde(default)]
        x1: f64,
        #[serde(default)]
        y1: f64,
        #[serde(default = "one")]
        x2: f64,
        #[serde(default)]
        y2: f64,
        #[serde(default, skip_serializing_if = "Units::is_default")]
        units: Units,
        #[serde(default, skip_serializing_if = "Spread::is_default")]
        spread: Spread,
        #[serde(default = "one_repeat", skip_serializing_if = "is_one_repeat")]
        repeats: u16,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        transform: Option<Matrix>,
        stops: Vec<Stop>,
    },
    Radial {
        #[serde(default = "half")]
        cx: f64,
        #[serde(default = "half")]
        cy: f64,
        #[serde(default = "half")]
        r: f64,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        fx: Option<f64>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        fy: Option<f64>,
        #[serde(default, skip_serializing_if = "Units::is_default")]
        units: Units,
        #[serde(default, skip_serializing_if = "Spread::is_default")]
        spread: Spread,
        #[serde(default = "one_repeat", skip_serializing_if = "is_one_repeat")]
        repeats: u16,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        transform: Option<Matrix>,
        stops: Vec<Stop>,
    },
}

impl Gradient {
    fn properties(&self) -> (Units, Spread, Option<Matrix>, &[Stop]) {
        match self {
            Self::Linear {
                units,
                spread,
                transform,
                stops,
                ..
            }
            | Self::Radial {
                units,
                spread,
                transform,
                stops,
                ..
            } => (*units, *spread, *transform, stops),
        }
    }

    pub(super) fn uses_user_space(&self) -> bool {
        self.properties().0 == Units::UserSpaceOnUse
    }

    pub(super) fn stops(&self) -> &[Stop] {
        self.properties().3
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        let (_, _, transform, stops) = self.properties();
        if !(1..=MAX_GRADIENT_REPEATS).contains(&self.repeats()) {
            return Err(format!(
                "gradient repeats must be from 1 to {MAX_GRADIENT_REPEATS}"
            ));
        }
        let coordinates = match self {
            Self::Linear { x1, y1, x2, y2, .. } => [*x1, *y1, *x2, *y2, 0.0],
            Self::Radial {
                cx, cy, r, fx, fy, ..
            } => {
                if *r <= 0.0 {
                    return Err("radial gradient radius must be positive".into());
                }
                [*cx, *cy, *r, fx.unwrap_or(*cx), fy.unwrap_or(*cy)]
            }
        };
        if !coordinates.into_iter().all(f64::is_finite) {
            return Err("gradient coordinates must be finite".into());
        }
        if let Some(transform) = transform {
            transform
                .validate()
                .map_err(|error| format!("invalid gradient transform: {error}"))?;
        }
        if !(2..=MAX_GRADIENT_STOPS).contains(&stops.len()) {
            return Err(format!("gradient requires 2 to {MAX_GRADIENT_STOPS} stops"));
        }
        let mut previous = 0.0;
        for stop in stops {
            if !(previous..=1.0).contains(&stop.offset) {
                return Err(
                    "gradient stop offsets must be nondecreasing and between 0 and 1".into(),
                );
            }
            if !(0.0..=1.0).contains(&stop.opacity) {
                return Err("gradient stop opacity must be between 0 and 1".into());
            }
            if stop
                .midpoint
                .is_some_and(|value| !(0.13..=0.87).contains(&value))
            {
                return Err("gradient midpoints must be from 0.13 to 0.87".into());
            }
            if !super::valid_hex_paint(&stop.color) {
                return Err("gradient stop color must be #RGB or #RRGGBB".into());
            }
            previous = stop.offset;
        }
        if stops.last().is_some_and(|stop| stop.midpoint.is_some())
            || stops
                .windows(2)
                .any(|pair| pair[0].midpoint.is_some() && pair[0].offset == pair[1].offset)
        {
            return Err(
                "a gradient midpoint requires a following stop with a different offset".into(),
            );
        }
        Ok(())
    }

    pub(super) fn repeats(&self) -> u16 {
        match self {
            Self::Linear { repeats, .. } | Self::Radial { repeats, .. } => *repeats,
        }
    }

    pub(super) fn displayed_stops(&self) -> Vec<Stop> {
        let stops = self.stops();
        let mut output = Vec::with_capacity(stops.len() * 2);
        for (index, stop) in stops.iter().enumerate() {
            output.push(stop.clone());
            if let Some(next) = stops.get(index + 1)
                && let Some(middle) = stop.midpoint
                && stop.offset != next.offset
            {
                output.push(Stop::interpolate_middle(stop, next, middle));
            }
        }
        output
    }

    pub(super) fn reverse(&mut self) {
        let stops = match self {
            Self::Linear { stops, .. } | Self::Radial { stops, .. } => stops,
        };
        stops.reverse();
        for index in 0..stops.len() {
            stops[index].offset = 1.0 - stops[index].offset;
            stops[index].midpoint = stops
                .get(index + 1)
                .and_then(|stop| stop.midpoint)
                .map(|mid| (1.0 - mid).clamp(0.13, 0.87));
        }
    }

    pub(super) fn restore_repeat_extent(&mut self) {
        let (_, spread, _, _) = self.properties();
        if spread == Spread::Pad || self.repeats() == 1 {
            return;
        }
        let repeats = f64::from(self.repeats());
        match self {
            Self::Linear { x1, y1, x2, y2, .. } => {
                *x2 = *x1 + (*x2 - *x1) * repeats;
                *y2 = *y1 + (*y2 - *y1) * repeats;
            }
            Self::Radial {
                cx, cy, r, fx, fy, ..
            } => {
                let (focus_x, focus_y) = (fx.unwrap_or(*cx), fy.unwrap_or(*cy));
                *cx = focus_x + (*cx - focus_x) * repeats;
                *cy = focus_y + (*cy - focus_y) * repeats;
                *r *= repeats;
            }
        }
    }

    fn write_svg(&self, output: &mut String, id: &str) {
        let (units, spread, transform, stops) = self.properties();
        let repeats = if spread == Spread::Pad {
            1.0
        } else {
            f64::from(self.repeats())
        };
        let within_repeat = |start: f64, end: f64| {
            if repeats == 1.0 {
                end
            } else {
                let amount = 1.0 / repeats;
                amount * end + (1.0 - amount) * start
            }
        };
        let tag = match self {
            Self::Linear { x1, y1, x2, y2, .. } => {
                let (x2, y2) = (within_repeat(*x1, *x2), within_repeat(*y1, *y2));
                let _ = write!(
                    output,
                    "    <linearGradient id=\"{id}\" x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\""
                );
                "linearGradient"
            }
            Self::Radial {
                cx, cy, r, fx, fy, ..
            } => {
                let (focus_x, focus_y) = (fx.unwrap_or(*cx), fy.unwrap_or(*cy));
                let (cx, cy, r) = (
                    within_repeat(focus_x, *cx),
                    within_repeat(focus_y, *cy),
                    r / repeats,
                );
                let _ = write!(
                    output,
                    "    <radialGradient id=\"{id}\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\""
                );
                if let Some(fx) = fx {
                    let _ = write!(output, " fx=\"{fx}\"");
                }
                if let Some(fy) = fy {
                    let _ = write!(output, " fy=\"{fy}\"");
                }
                "radialGradient"
            }
        };
        if self.repeats() != 1 {
            let _ = write!(output, " data-liris-repeats=\"{}\"", self.repeats());
        }
        if units == Units::UserSpaceOnUse {
            output.push_str(" gradientUnits=\"userSpaceOnUse\"");
        }
        match spread {
            Spread::Pad => {}
            Spread::Repeat => output.push_str(" spreadMethod=\"repeat\""),
            Spread::Reflect => output.push_str(" spreadMethod=\"reflect\""),
        }
        if let Some(transform) = transform {
            output.push_str(" gradientTransform=\"");
            transform.write_svg(output);
            output.push('"');
        }
        output.push_str(">\n");
        for (index, stop) in stops.iter().enumerate() {
            write_stop(output, stop, None);
            if let Some(next) = stops.get(index + 1)
                && let Some(middle) = stop.midpoint
                && stop.offset != next.offset
            {
                write_stop(
                    output,
                    &Stop::interpolate_middle(stop, next, middle),
                    Some(middle),
                );
            }
        }
        let _ = writeln!(output, "    </{tag}>");
    }
}

impl Stop {
    pub(super) fn interpolate_middle(left: &Self, right: &Self, midpoint: f64) -> Self {
        fn rgb(hex: &str) -> [u8; 3] {
            let bytes = hex.as_bytes();
            let nibble = |byte: u8| char::from(byte).to_digit(16).unwrap_or_default() as u8;
            if bytes.len() == 4 {
                [
                    nibble(bytes[1]) * 17,
                    nibble(bytes[2]) * 17,
                    nibble(bytes[3]) * 17,
                ]
            } else {
                std::array::from_fn(|i| nibble(bytes[1 + i * 2]) * 16 + nibble(bytes[2 + i * 2]))
            }
        }
        let a = rgb(&left.color);
        let b = rgb(&right.color);
        let middle =
            std::array::from_fn::<_, 3, _>(|i| (u16::from(a[i]) + u16::from(b[i])).div_ceil(2));
        Self {
            offset: left.offset + (right.offset - left.offset) * midpoint,
            color: format!("#{:02x}{:02x}{:02x}", middle[0], middle[1], middle[2]),
            opacity: (left.opacity + right.opacity) * 0.5,
            midpoint: None,
        }
    }
}

fn write_stop(output: &mut String, stop: &Stop, marker: Option<f64>) {
    let _ = write!(
        output,
        "      <stop offset=\"{}\" stop-color=\"{}\"",
        stop.offset, stop.color
    );
    if stop.opacity != 1.0 {
        let _ = write!(output, " stop-opacity=\"{}\"", stop.opacity);
    }
    if let Some(midpoint) = marker {
        let _ = write!(output, " data-liris-midpoint=\"{midpoint}\"");
    }
    output.push_str(
        "/>
",
    );
}

pub(super) type GradientIds = BTreeMap<String, String>;

#[derive(Default)]
pub(super) struct SvgPaintIds {
    pub(super) rasters: super::raster::RasterIds,
    pub(super) gradients: GradientIds,
    pub(super) patterns: BTreeMap<String, String>,
    pub(super) effects: BTreeMap<String, String>,
}

impl Document {
    pub(super) fn write_gradient_defs(
        &self,
        output: &mut String,
        visible: &HashSet<&str>,
    ) -> GradientIds {
        let masks: HashSet<_> = self
            .groups
            .iter()
            .filter(|group| visible.contains(group.id.as_str()))
            .filter_map(|group| group.clip.as_deref())
            .collect();
        let mut bindings = GradientIds::new();
        let layers = self.layers.iter().filter(|layer| {
            layer.gradient.is_some()
                && (visible.contains(layer.id.as_str())
                    || (masks.contains(layer.id.as_str()) && layer.visible && layer.opacity != 0.0))
        });
        let used_ids: HashSet<_> = self
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .chain(self.groups.iter().map(|group| group.id.as_str()))
            .collect();
        for (index, layer) in layers.enumerate() {
            if index == 0 {
                output.push_str("  <defs>\n");
            }
            let mut id = format!("_liris_gradient_{index}");
            while used_ids.contains(id.as_str()) {
                id.push('_');
            }
            layer
                .gradient
                .as_ref()
                .expect("gradient layer")
                .write_svg(output, &id);
            bindings.insert(layer.id.clone(), id);
        }
        if !bindings.is_empty() {
            output.push_str("  </defs>\n");
        }
        bindings
    }
}

impl super::Layer {
    pub(super) fn write_svg_fill(
        &self,
        output: &mut String,
        gradients: &GradientIds,
        patterns: &BTreeMap<String, String>,
    ) {
        if let Some(id) = gradients.get(&self.id).or_else(|| patterns.get(&self.id)) {
            let _ = write!(output, " fill=\"url(#{id})\"");
        } else {
            let _ = write!(output, " fill=\"{}\"", self.fill);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::AnimationOptions;

    fn linear() -> Value {
        json!({"kind":"linear","x1":0,"y1":0,"x2":1,"y2":0,"stops":[
            {"offset":0,"color":"#123456"},
            {"offset":0.5,"color":"#ee0030"},
            {"offset":0.5,"color":"#fff","opacity":0.8},
            {"offset":1,"color":"#2899cc"},
        ]})
    }

    fn rect(id: &str) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":2,"y":4,"width":18,"height":12})
    }

    #[test]
    fn gradients_are_editable_and_preserve_legacy_solid_semantics() {
        let mut doc = Document::new(22, 20).unwrap();
        let mut create = rect("paint");
        create["gradient"] = linear();
        doc.edit(&[create]).unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][0]["fill"], "#123456");
        assert_eq!(state["layers"][0]["gradient"]["stops"][2]["opacity"], 0.8);
        let before = doc.render_png(None, 1, None).unwrap();
        let reopen = Document::from_svg(&doc.svg().unwrap()).unwrap();
        assert_eq!(reopen.inspect(), state);
        assert_eq!(reopen.render_png(None, 1, None).unwrap(), before);
        let reopened_native: Document = serde_json::from_value(state).unwrap();
        assert_eq!(reopened_native.inspect(), doc.inspect());
        doc.edit(&[json!({"op":"set","id":"paint","fill":"none"})])
            .unwrap();
        assert!(doc.inspect()["layers"][0].get("gradient").is_none());
        assert!(!doc.svg().unwrap().contains("Gradient"));
    }

    #[test]
    fn gradient_validation_is_atomic_for_shape_group_and_raster() {
        let mut doc = Document::new(24, 24).unwrap();
        doc.edit(&[
            rect("base"),
            rect("child"),
            json!({"op":"group","id":"group","members":["base","child"]}),
        ])
        .unwrap();
        let png = crate::png_render::encode_png(1, 1, vec![0, 0, 0, 255]).unwrap();
        doc.apply_raster(crate::raster::Placement::new(&png, "image", 0.0, 0.0).unwrap())
            .unwrap();
        let before = doc.inspect();
        for bad in [
            json!(null),
            json!({}),
            json!({"kind":"linear","stops":[]}),
            json!({"kind":"linear","unrecognized":true,"stops":[{"offset":0,"color":"#000"},{"offset":1,"color":"#fff"}]}),
            json!({"kind":"linear","stops":[{"offset":0.5,"color":"#000"},{"offset":0,"color":"#fff"}]}),
            json!({"kind":"linear","stops":[{"offset":0,"color":"red"},{"offset":1,"color":"#fff"}]}),
            json!({"kind":"linear","stops":[{"offset":0,"color":"#000","opacity":1.1},{"offset":1,"color":"#fff"}]}),
            json!({"kind":"radial","r":0,"stops":[{"offset":0,"color":"#000"},{"offset":1,"color":"#fff"}]}),
            json!({"kind":"linear","transform":[1,0,0,0,0,0],"stops":[{"offset":0,"color":"#000"},{"offset":1,"color":"#fff"}]}),
            json!({"kind":"linear","stops":vec![json!({"offset":0,"color":"#000"});65]}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set","id":"base","gradient":bad})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        for bad in [
            json!({"op":"set","id":"base","gradient":linear(),"fill":"#000"}),
            json!({"op":"set","id":"group","gradient":linear()}),
            json!({"op":"set","id":"image","gradient":linear()}),
            json!({"op":"create","id":"both","kind":"rectangle","x":0,"y":0,"width":2,"height":2,"fill":"#000","gradient":linear()}),
        ] {
            assert!(doc.edit(&[bad]).is_err());
            assert_eq!(doc.inspect(), before);
        }
        doc.edit(&[json!({"op":"set","id":"base","gradient":linear()})])
            .unwrap();
        let mut invalid_stored = doc.inspect();
        invalid_stored["layers"][0]["fill"] = json!("#000");
        assert!(serde_json::from_value::<Document>(invalid_stored).is_err());
    }

    #[test]
    fn gradient_masks_keep_painted_fill_and_hidden_gradients_do_not_leak() {
        let mut doc = Document::new(24, 24).unwrap();
        doc.edit(&[
            rect("_liris_gradient_0"),
            rect("mask"),
            rect("child"),
            json!({"op":"group","id":"group","members":["mask","child"]}),
            json!({"op":"clip","id":"group","mask":"mask"}),
            json!({"op":"set","id":"mask","gradient":linear(),"stroke":"#fff"}),
        ])
        .unwrap();
        let svg = doc.svg().unwrap();
        assert!(svg.contains(r#"id="_liris_gradient_0_""#));
        assert!(svg.contains(r##"<use href="#mask" fill="url(#_liris_gradient_0_)""##));
        let reopen = Document::from_svg(&svg).unwrap();
        assert_eq!(
            reopen.inspect()["layers"][1]["gradient"],
            doc.inspect()["layers"][1]["gradient"]
        );
        assert_eq!(
            reopen.render_png(None, 2, None).unwrap(),
            doc.render_png(None, 2, None).unwrap()
        );
        doc.edit(&[json!({"op":"set","id":"group","visible":false})])
            .unwrap();
        assert!(!doc.svg().unwrap().contains("#123456"));
        assert!(!doc.svg().unwrap().contains("Gradient"));
    }

    #[test]
    fn gradients_render_through_animation_and_reject_destructive_booleans() {
        let mut doc = Document::new(30, 24).unwrap();
        doc.edit(&[
            rect("moving"),
            rect("under"),
            json!({"op":"set","id":"moving","gradient":linear()}),
            json!({"op":"set_timeline","fps":3,"frames":2}),
            json!({"op":"set_key","id":"moving","frame":0,"x":0}),
            json!({"op":"set_key","id":"moving","frame":1,"x":7}),
        ])
        .unwrap();
        let first = doc.at_frame(0).unwrap().render_png(None, 1, None).unwrap();
        let second = doc.at_frame(1).unwrap().render_png(None, 1, None).unwrap();
        assert_ne!(first, second);
        let apng = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        assert!(apng.windows(4).any(|bytes| bytes == b"acTL"));
        doc.edit(&[
            json!({"op":"remove_key","id":"moving","frame":0}),
            json!({"op":"remove_key","id":"moving","frame":1}),
        ])
        .unwrap();
        let before = doc.inspect();
        let error = doc
            .edit(&[
                json!({"op":"boolean","id":"result","mode":"union","members":["moving","under"]}),
            ])
            .unwrap_err();
        assert!(error.contains("gradient"));
        assert_eq!(doc.inspect(), before);
    }
}
