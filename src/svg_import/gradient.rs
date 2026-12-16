use std::collections::{HashMap, HashSet};

use roxmltree::Node;

use crate::gradient::{Gradient, MAX_GRADIENT_STOPS, Spread, Stop, Units};

use super::{
    MAX_BYTES, MAX_DEPTH, at_element, color, element_children, finite_number, length,
    parse_transform, valid_layer_id,
};

const XLINK: &str = "http://www.w3.org/1999/xlink";
const PROPERTIES: [&str; 13] = [
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "fx",
    "fy",
    "gradientUnits",
    "spreadMethod",
    "gradientTransform",
    "data-liris-repeats",
];

pub(super) fn is_gradient(node: Node<'_, '_>) -> bool {
    matches!(node.tag_name().name(), "linearGradient" | "radialGradient")
}

pub(super) fn paint_value(value: &str) -> Result<String, String> {
    if value.starts_with("url(") {
        return Ok(format!("url(#{})", paint_reference(value)?));
    }
    color(value)
}

fn paint_reference(value: &str) -> Result<&str, String> {
    let raw = value
        .strip_prefix("url(")
        .and_then(|value| value.strip_suffix(')'))
        .map(str::trim)
        .ok_or("unsupported SVG paint: expected a local gradient url()")?;
    let raw = raw
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .or_else(|| {
            raw.strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
        })
        .unwrap_or(raw);
    raw.strip_prefix('#')
        .filter(|id| valid_layer_id(id))
        .ok_or_else(|| "unsupported SVG paint: gradient URL must reference a local ID".into())
}

#[derive(Default)]
pub(super) struct Gradients {
    resolved: HashMap<String, Gradient>,
    expanded_bytes: usize,
}

#[derive(Clone)]
struct Source<'a> {
    radial: bool,
    attrs: [Option<&'a str>; PROPERTIES.len()],
    stops: Vec<Stop>,
    href: Option<&'a str>,
    nesting: usize,
}

impl Gradients {
    pub(super) fn collect(
        root: Node<'_, '_>,
        viewport: (f64, f64),
        ids: &HashMap<&str, usize>,
    ) -> Result<Self, String> {
        let mut sources = HashMap::new();
        for node in root
            .descendants()
            .filter(|node| node.is_element() && is_gradient(*node))
        {
            let (id, source) = at_element(node, || {
                if node.tag_name().namespace() != root.tag_name().namespace()
                    || !node
                        .parent_element()
                        .is_some_and(|parent| parent.has_tag_name("defs"))
                {
                    return Err("SVG gradients must belong to defs".into());
                }
                let id = node
                    .attribute("id")
                    .filter(|id| valid_layer_id(id))
                    .ok_or("gradient requires a valid local ID")?;
                if ids.get(id) != Some(&1) {
                    return Err(format!("ambiguous SVG gradient ID {id:?}"));
                }
                Ok((id, Source::parse(node)?))
            })?;
            sources.insert(id, source);
        }
        let mut effective = HashMap::new();
        let mut result = Self::default();
        let mut definition_bytes = 0;
        for &id in sources.keys() {
            let mut visiting = HashSet::new();
            let resolved = resolve(id, &sources, &mut effective, &mut visiting)?;
            definition_bytes += gradient_bytes(resolved.stops.len());
            if definition_bytes > MAX_BYTES {
                return Err("expanded SVG gradient definitions exceed the input byte limit".into());
            }
            let gradient = resolved.materialize(viewport)?;
            result.resolved.insert(id.to_owned(), gradient);
        }
        Ok(result)
    }

    pub(super) fn paint(&mut self, paint: &str) -> Result<Option<Gradient>, String> {
        if !paint.starts_with("url(") {
            return Ok(None);
        }
        let id = paint_reference(paint)?;
        let gradient = self
            .resolved
            .get(id)
            .ok_or_else(|| format!("unsupported SVG paint: unknown gradient #{id}"))?;
        self.expanded_bytes += gradient_bytes(gradient.stops().len());
        if self.expanded_bytes > MAX_BYTES {
            return Err("expanded SVG gradient fills exceed the input byte limit".into());
        }
        Ok(Some(gradient.clone()))
    }
}

fn gradient_bytes(stops: usize) -> usize {
    128 + stops * 64
}

fn resolve<'a>(
    id: &'a str,
    sources: &HashMap<&'a str, Source<'a>>,
    effective: &mut HashMap<&'a str, Source<'a>>,
    visiting: &mut HashSet<&'a str>,
) -> Result<Source<'a>, String> {
    if let Some(source) = effective.get(id) {
        return Ok(source.clone());
    }
    if visiting.len() >= MAX_DEPTH || !visiting.insert(id) {
        return Err("SVG gradient reference cycle or nesting beyond the depth limit".into());
    }
    let mut source = sources
        .get(id)
        .cloned()
        .ok_or_else(|| format!("unknown SVG gradient reference #{id}"))?;
    if let Some(parent_id) = source.href {
        let parent = resolve(parent_id, sources, effective, visiting)?;
        source.nesting = parent.nesting + 1;
        if source.nesting > MAX_DEPTH {
            return Err("SVG gradient reference nesting exceeds the depth limit".into());
        }
        for (local, inherited) in source.attrs.iter_mut().zip(parent.attrs) {
            *local = local.or(inherited);
        }
        if source.stops.is_empty() {
            source.stops = parent.stops;
        }
    }
    visiting.remove(id);
    effective.insert(id, source.clone());
    Ok(source)
}

impl<'a> Source<'a> {
    fn parse(node: Node<'a, '_>) -> Result<Self, String> {
        let radial = node.has_tag_name("radialGradient");
        let local_href = node
            .attributes()
            .find(|attr| attr.name() == "href" && attr.namespace().is_none())
            .map(|attr| attr.value());
        let legacy_href = node.attribute((XLINK, "href"));
        if matches!((local_href, legacy_href), (Some(a), Some(b)) if a.trim() != b.trim()) {
            return Err("SVG gradient href and xlink:href must agree".into());
        }
        let href = local_href
            .or(legacy_href)
            .map(|value| {
                value
                    .trim()
                    .strip_prefix('#')
                    .filter(|id| valid_layer_id(id))
                    .ok_or("SVG gradient href must reference a local gradient")
            })
            .transpose()?;
        for attr in node.attributes() {
            let key = attr.name();
            if key == "href" && matches!(attr.namespace(), None | Some(XLINK)) {
                continue;
            }
            let geometry = if radial {
                &PROPERTIES[4..9]
            } else {
                &PROPERTIES[0..4]
            };
            if attr.namespace().is_some()
                || !(key == "id" || geometry.contains(&key) || PROPERTIES[9..].contains(&key))
            {
                return Err(format!("unsupported SVG gradient attribute {key:?}"));
            }
        }
        let mut stops = Vec::new();
        for child in element_children(node) {
            if child.tag_name().namespace() != node.tag_name().namespace()
                || !child.has_tag_name("stop")
            {
                return Err("SVG gradients support only stop elements".into());
            }
            if stops.len() >= MAX_GRADIENT_STOPS * 2 - 1 {
                return Err(format!(
                    "SVG gradient exceeds {} stops including midpoint samples",
                    MAX_GRADIENT_STOPS * 2 - 1
                ));
            }
            stops.push(at_element(child, || stop(child))?);
        }
        Ok(Self {
            radial,
            attrs: PROPERTIES.map(|key| node.attribute(key)),
            stops: reconstruct_midpoints(stops),
            href,
            nesting: 1,
        })
    }

    fn materialize(self, viewport: (f64, f64)) -> Result<Gradient, String> {
        let [
            x1,
            y1,
            x2,
            y2,
            cx,
            cy,
            r,
            fx,
            fy,
            units,
            spread,
            transform,
            repeats,
        ] = self.attrs;
        let repeats = repeats
            .map(str::parse::<u16>)
            .transpose()
            .map_err(|_| "invalid SVG gradient repeat count")?
            .unwrap_or(1);
        let units = match units.map(str::trim) {
            None | Some("objectBoundingBox") => Units::ObjectBoundingBox,
            Some("userSpaceOnUse") => Units::UserSpaceOnUse,
            Some(value) => return Err(format!("unsupported SVG gradientUnits {value:?}")),
        };
        let spread = match spread.map(str::trim) {
            None | Some("pad") => Spread::Pad,
            Some("reflect") => Spread::Reflect,
            Some("repeat") => Spread::Repeat,
            Some(value) => return Err(format!("unsupported SVG spreadMethod {value:?}")),
        };
        let transform = transform
            .map(parse_transform)
            .transpose()?
            .map(|transform| transform.matrix);
        let (w, h) = if units == Units::ObjectBoundingBox {
            (1.0, 1.0)
        } else {
            viewport
        };
        let diagonal = w.hypot(h) / std::f64::consts::SQRT_2;
        let coordinate = |value: Option<&str>, basis, fallback| -> Result<f64, String> {
            value.map_or(Ok(fallback * basis), |value| {
                coordinate(value, units, basis)
            })
        };
        let mut gradient = if self.radial {
            Gradient::Radial {
                cx: coordinate(cx, w, 0.5)?,
                cy: coordinate(cy, h, 0.5)?,
                r: coordinate(r, diagonal, 0.5)?,
                fx: fx
                    .map(|value| super::gradient::coordinate(value, units, w))
                    .transpose()?,
                fy: fy
                    .map(|value| super::gradient::coordinate(value, units, h))
                    .transpose()?,
                units,
                spread,
                repeats,
                transform,
                stops: self.stops,
            }
        } else {
            Gradient::Linear {
                x1: coordinate(x1, w, 0.0)?,
                y1: coordinate(y1, h, 0.0)?,
                x2: coordinate(x2, w, 1.0)?,
                y2: coordinate(y2, h, 0.0)?,
                units,
                spread,
                repeats,
                transform,
                stops: self.stops,
            }
        };
        gradient.restore_repeat_extent();
        gradient.validate()?;
        Ok(gradient)
    }
}

fn coordinate(value: &str, units: Units, basis: f64) -> Result<f64, String> {
    let value = value.trim();
    if let Some(percent) = value.strip_suffix('%') {
        return Ok((finite_number(percent)? / 100.0) * basis);
    }
    if units == Units::UserSpaceOnUse {
        length(value)
    } else {
        finite_number(value)
    }
}

fn ratio(value: &str) -> Result<f64, String> {
    let value = value.trim();
    let resolved = match value.strip_suffix('%') {
        Some(percent) => finite_number(percent)? / 100.0,
        None => finite_number(value)?,
    };
    if !(0.0..=1.0).contains(&resolved) {
        return Err("SVG stop offset and opacity must be between 0 and 1".into());
    }
    Ok(resolved)
}

fn stop(node: Node<'_, '_>) -> Result<Stop, String> {
    if element_children(node).next().is_some()
        || node.children().any(|child| {
            child.is_text() && child.text().is_some_and(|text| !text.trim().is_empty())
        })
    {
        return Err("unsupported SVG gradient stop content".into());
    }
    let mut stop_color = node.attribute("stop-color").unwrap_or("#000000");
    let mut stop_opacity = node.attribute("stop-opacity").unwrap_or("1");
    for attr in node.attributes() {
        if attr.namespace().is_some()
            || !matches!(
                attr.name(),
                "offset"
                    | "stop-color"
                    | "stop-opacity"
                    | "style"
                    | "data-liris-midpoint"
                    | "data-vc-midpoint"
            )
        {
            return Err(format!(
                "unsupported SVG gradient stop attribute {:?}",
                attr.name()
            ));
        }
    }
    if let Some(style) = node.attribute("style") {
        for entry in style
            .split(';')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let (property, value) = entry
                .split_once(':')
                .ok_or("invalid SVG gradient stop style")?;
            match property.trim() {
                "stop-color" => stop_color = value.trim(),
                "stop-opacity" => stop_opacity = value.trim(),
                property => {
                    return Err(format!(
                        "unsupported SVG gradient stop property {property:?}"
                    ));
                }
            }
        }
    }
    Ok(Stop {
        offset: ratio(node.attribute("offset").unwrap_or("0"))?,
        color: color(stop_color.trim())?,
        opacity: ratio(stop_opacity)?,
        midpoint: node
            .attribute("data-liris-midpoint")
            .or_else(|| node.attribute("data-vc-midpoint"))
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| (0.13..=0.87).contains(value)),
    })
}

// A marked midpoint is still an ordinary SVG stop. Recover authoring data only
// when its visible paint agrees with the stopped ramp on either side.
fn reconstruct_midpoints(stops: Vec<Stop>) -> Vec<Stop> {
    let mut authored: Vec<Stop> = Vec::new();
    for (index, mut stop) in stops.iter().cloned().enumerate() {
        if let Some(mid) = stop.midpoint
            && let Some(left) = authored.last_mut()
            && let Some(right) = stops.get(index + 1)
            && left.midpoint.is_none()
            && right.midpoint.is_none()
            && left.offset < right.offset
        {
            let expected = Stop::interpolate_middle(left, right, mid);
            if (expected.offset - stop.offset).abs() <= 0.00051
                && (expected.opacity - stop.opacity).abs() <= 0.00051
                && expected.color.eq_ignore_ascii_case(&stop.color)
            {
                left.midpoint = Some(mid);
                continue;
            }
        }
        stop.midpoint = None;
        authored.push(stop);
    }
    authored
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Document;

    #[test]
    fn svg_local_gradient_inheritance_percentages_and_paint_are_editable() {
        let svg = r##"<svg width="20" height="10" xmlns:xlink="http://www.w3.org/1999/xlink">
            <defs>
              <linearGradient id="base" gradientUnits="userSpaceOnUse" x2="75%" spreadMethod="reflect"
                              gradientTransform="translate(1 0)">
                <stop offset="10%" stop-color="#a20"/><stop offset="0.7" style="stop-color:#fff;stop-opacity:60%"/>
              </linearGradient>
              <linearGradient id="derived" xlink:href="#base" y2="50%"/>
            </defs>
            <g fill="url(#derived)" transform="translate(2 1)">
              <rect id="one" width="10" height="4"/>
              <rect id="two" width="10" height="4" y="5"/>
            </g>
        </svg>"##;
        let mut document = Document::from_svg(svg).unwrap();
        let state = document.inspect();
        let gradient = &state["layers"][0]["gradient"];
        assert_eq!(gradient["x2"], 15.0);
        assert_eq!(gradient["y2"], 5.0);
        assert_eq!(gradient["spread"], "reflect");
        assert_eq!(gradient["transform"], json!([1.0, 0.0, 0.0, 1.0, 1.0, 0.0]));
        assert_eq!(gradient["stops"][1]["opacity"], 0.6);
        assert_eq!(gradient, &state["layers"][1]["gradient"]);
        document
            .edit(&[json!({"op":"set","id":"one","fill":"#000"})])
            .unwrap();
        assert!(document.inspect()["layers"][0].get("gradient").is_none());
        assert_eq!(&document.inspect()["layers"][1]["gradient"], gradient);
    }

    #[test]
    fn svg_gradient_rejects_external_cycles_and_unhandled_stops() {
        for defs in [
            r##"<linearGradient id="x" href="file.svg#g"/>"##,
            r##"<linearGradient id="x" href="#y"/><linearGradient id="y" href="#x"/>"##,
            r##"<linearGradient id="x" href="#missing"/>"##,
            r##"<linearGradient id="x"><stop offset="0"/><stop offset="110%"/></linearGradient>"##,
            r##"<radialGradient id="x" fr="1"><stop offset="0"/><stop offset="1"/></radialGradient>"##,
            r##"<linearGradient id="x"><stop offset="0" style="filter:url(#z)"/><stop offset="1"/></linearGradient>"##,
            r##"<linearGradient id="x"><stop offset="0"/><stop offset="1"/></linearGradient><linearGradient id="x" />"##,
        ] {
            let source = format!(
                r##"<svg width="10" height="10"><defs>{defs}</defs><rect width="10" height="10" fill="url(#x)"/></svg>"##
            );
            assert!(Document::from_svg(&source).is_err(), "{source}");
        }
    }
}
