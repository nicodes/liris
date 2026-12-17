use std::collections::{BTreeMap, BTreeSet};

use roxmltree::Node;
use serde_json::{Value, json};
use svgtypes::{TransformListParser, TransformListToken};

use crate::{Document, Layer, timeline::Keyframe, valid_layer_id};

use super::{MAX_IMPORTED_FRAMES, timeline, xml};

const SVG_NS: &str = "http://www.w3.org/2000/svg";

pub(super) fn read(bytes: &[u8], fps: f64) -> Result<(Document, Value), String> {
    let tree = xml(bytes)?;
    timeline(fps, 1)?;
    let source = std::str::from_utf8(bytes).map_err(|_| "SVG artwork must be UTF-8")?;
    let matches = |node: &Node<'_, '_>| {
        node.is_element() && matches!(node.tag_name().namespace(), None | Some(SVG_NS))
    };
    let mut names = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for node in tree.descendants().filter(matches) {
        if let Some(id) = node.attribute("id")
            && !names.insert(id.to_owned())
        {
            duplicates.insert(id.to_owned());
        }
    }
    let mut edits = Vec::new();
    let mut remapped = BTreeMap::new();
    let mut specs = Vec::new();
    let mut warnings = BTreeSet::new();
    for node in tree
        .descendants()
        .filter(matches)
        .filter(|node| animated(node.tag_name().name()))
    {
        if node
            .ancestors()
            .skip(1)
            .any(|parent| animated(parent.tag_name().name()))
        {
            continue;
        }
        edits.push((node.range(), String::new()));
        if specs.len() >= 256 {
            return Err("SVG exceeds the editable animation count".into());
        }
        let Ok(mut spec) = Spec::read(node, fps).inspect_err(|reason| {
            warnings.insert(reason.clone());
        }) else {
            continue;
        };
        let actor = node.parent_element().ok_or("SVG animation has no target")?;
        let geometry = if actor.tag_name().name() == "g" {
            actor
                .descendants()
                .filter(matches)
                .filter(|child| primitive(child.tag_name().name()))
                .collect::<Vec<_>>()
        } else if primitive(actor.tag_name().name()) {
            vec![actor]
        } else {
            Vec::new()
        };
        if geometry.is_empty()
            || geometry.len() > 64
            || spec.mode == Mode::Opacity && !primitive(actor.tag_name().name())
        {
            warnings.insert("SVG animation targets require editable geometry, and opacity animation requires a shape rather than a group.".into());
            continue;
        }
        if actor.ancestors().any(|item| {
            matches!(
                item.tag_name().name(),
                "defs" | "clipPath" | "mask" | "pattern" | "linearGradient" | "radialGradient"
            )
        }) {
            warnings.insert(
                "SVG animation inside paint servers or clipping definitions is omitted.".into(),
            );
            continue;
        }
        if spec.mode != Mode::Opacity
            && geometry.iter().any(|shape| {
                shape.ancestors().any(|item| {
                    item.attribute("transform")
                        .is_some_and(|text| translation(text).is_none())
                })
            })
        {
            warnings.insert(
                "SVG position animation requires translation-only ancestor transforms.".into(),
            );
            continue;
        }
        if spec.mode == Mode::Translate {
            spec.base = actor
                .attribute("transform")
                .and_then(translation)
                .unwrap_or([0.0, 0.0]);
        } else if matches!(spec.mode, Mode::X | Mode::Y) {
            if actor.tag_name().name() != "rect" {
                warnings.insert("SVG x and y attribute animation requires a rectangle.".into());
                continue;
            }
            let field = if spec.mode == Mode::X { "x" } else { "y" };
            let base = actor
                .attribute(field)
                .unwrap_or("0")
                .trim_end_matches("px")
                .parse::<f64>()
                .map_err(|_| "SVG animated coordinates require a numerical base value")?;
            spec.base = [base, 0.0];
        }
        spec.layers.clear();
        for shape in geometry {
            let id = if let Some(id) = shape.attribute("id") {
                if !valid_layer_id(id) || duplicates.contains(id) {
                    return Err("SVG animated elements require unique editable IDs".into());
                }
                id.to_owned()
            } else if let Some(id) = remapped.get(&shape.range().start) {
                String::clone(id)
            } else {
                let mut id = format!("animated-{}", shape.range().start);
                while !names.insert(id.clone()) {
                    id.push('-');
                }
                let start = shape.range().start + 1;
                let tag_end = source[start..]
                    .find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '/' | '>'))
                    .map(|offset| start + offset)
                    .ok_or("malformed SVG geometry start")?;
                edits.push((tag_end..tag_end, format!(" id=\"{id}\"")));
                remapped.insert(shape.range().start, id.clone());
                id
            };
            spec.layers.push(id);
        }
        if spec.quantized {
            warnings.insert("SVG animation times were rounded to the nearest native frame.".into());
        }
        specs.push(spec);
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut artwork = source.to_owned();
    for (range, text) in edits {
        artwork.replace_range(range, &text);
    }
    let mut document = Document::from_svg(&artwork)?;
    let mut frame_count = 1;
    let mut owned = BTreeSet::new();
    let mut channels = 0;
    for spec in &specs {
        for id in &spec.layers {
            let Some(layer) = document.layers.iter().find(|layer| layer.id == *id) else {
                warnings.insert(
                    "An SVG animation target could not be mapped to an editable shape.".into(),
                );
                continue;
            };
            let fields = spec.fields();
            if fields
                .iter()
                .any(|field| owned.contains(&(id.clone(), *field)))
            {
                warnings.insert("Multiple SVG animations on the same channel use the first supported animation.".into());
                continue;
            }
            for field in fields {
                owned.insert((id.clone(), *field));
            }
            let keys = spec.keys(layer)?;
            frame_count = frame_count.max(keys.last().map_or(1, |key| key.frame + 1));
            let id = layer.id.clone();
            document.timeline = Some(timeline(fps, frame_count)?);
            for key in keys {
                document.set_key(&id, key)?;
            }
            channels += fields.len();
        }
    }
    document.timeline = Some(timeline(fps, frame_count)?);
    let state = json!({"scene":1,"scene_count":1,"width":document.width,"height":document.height,"fps":fps,"frames":frame_count,
        "animated_channels":channels,"path_count":document.layers.len(),"warnings":warnings});
    Ok((document, state))
}

fn animated(tag: &str) -> bool {
    matches!(
        tag,
        "animate" | "animateTransform" | "animateMotion" | "animateColor" | "set"
    )
}
fn primitive(tag: &str) -> bool {
    matches!(
        tag,
        "rect" | "circle" | "ellipse" | "path" | "line" | "polyline" | "polygon"
    )
}

fn translation(text: &str) -> Option<[f64; 2]> {
    let mut position = [0.0, 0.0];
    for token in TransformListParser::from(text) {
        if let TransformListToken::Translate { tx, ty } = token.ok()? {
            position[0] += tx;
            position[1] += ty;
        } else {
            return None;
        }
    }
    Some(position)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Opacity,
    X,
    Y,
    Translate,
}

struct Spec {
    mode: Mode,
    base: [f64; 2],
    frames: Vec<(u32, [f64; 2])>,
    discrete: bool,
    freeze: bool,
    quantized: bool,
    layers: Vec<String>,
}

impl Spec {
    fn read(node: Node<'_, '_>, fps: f64) -> Result<Self, String> {
        if node.attributes().any(|attr| {
            !matches!(
                attr.name(),
                "attributeName"
                    | "type"
                    | "begin"
                    | "dur"
                    | "values"
                    | "from"
                    | "to"
                    | "calcMode"
                    | "keyTimes"
                    | "fill"
                    | "id"
                    | "additive"
                    | "accumulate"
                    | "repeatCount"
            )
        }) || node
            .attribute("repeatCount")
            .is_some_and(|value| value != "1")
            || node
                .attribute("additive")
                .is_some_and(|value| value != "replace")
            || node
                .attribute("accumulate")
                .is_some_and(|value| value != "none")
            || node.children().any(|child| child.is_element())
        {
            return Err(
                "SVG animation with repeats, external targets or unsupported timing is omitted."
                    .into(),
            );
        }
        let mode =
            match (
                node.tag_name().name(),
                node.attribute("attributeName"),
                node.attribute("type"),
            ) {
                ("animate", Some("opacity"), None) => Mode::Opacity,
                ("animate", Some("x"), None) => Mode::X,
                ("animate", Some("y"), None) => Mode::Y,
                ("animateTransform", Some("transform"), Some("translate")) => Mode::Translate,
                _ => return Err(
                    "SVG animation outside opacity, rectangle position and translation is omitted."
                        .into(),
                ),
            };
        let discrete = match node.attribute("calcMode") {
            None | Some("linear") => false,
            Some("discrete") => true,
            _ => return Err("SVG spline and paced animations are omitted.".into()),
        };
        let freeze = match node.attribute("fill") {
            None | Some("remove") => false,
            Some("freeze") => true,
            _ => return Err("unsupported SVG animation fill timing is omitted.".into()),
        };
        let begin = node
            .attribute("begin")
            .map(clock)
            .transpose()?
            .unwrap_or(0.0);
        let duration = clock(
            node.attribute("dur")
                .ok_or("SVG animation without an explicit duration is omitted.")?,
        )?;
        if duration <= 0.0 {
            return Err("SVG animation requires a positive duration.".into());
        }
        let parts = if let Some(values) = node.attribute("values") {
            values.split(';').collect::<Vec<_>>()
        } else {
            vec![
                node.attribute("from")
                    .ok_or("SVG animation without a from value is omitted.")?,
                node.attribute("to")
                    .ok_or("SVG animation without a to value is omitted.")?,
            ]
        };
        if !(2..=64).contains(&parts.len()) {
            return Err("SVG animation must specify 2 to 64 key values.".into());
        }
        let times = if let Some(times) = node.attribute("keyTimes") {
            let keys = times
                .split(';')
                .map(|item| numeric(item.trim()))
                .collect::<Result<Vec<_>, _>>()?;
            if keys.len() != parts.len()
                || keys.first() != Some(&0.0)
                || keys.last().is_none_or(|value| *value > 1.0)
                || !discrete && keys.last() != Some(&1.0)
                || keys.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err("SVG keyTimes require a matching, increasing key interval.".into());
            }
            keys
        } else {
            let denominator = if discrete {
                parts.len()
            } else {
                parts.len() - 1
            };
            (0..parts.len())
                .map(|index| index as f64 / denominator as f64)
                .collect()
        };
        let mut quantized = false;
        let mut frames = Vec::new();
        for (part, time) in parts.into_iter().zip(times) {
            let time = (begin + time * duration) * fps;
            let frame = frame_number(time)?;
            quantized |= (f64::from(frame) - time).abs() > 1e-7;
            if frames
                .last()
                .is_some_and(|(previous, _)| *previous >= frame)
            {
                return Err(
                    "SVG timing collapses multiple keys at the requested frame rate.".into(),
                );
            }
            frames.push((frame, value(part, mode)?));
        }
        let end = frame_number((begin + duration) * fps)?;
        let (last_frame, last_value) = *frames.last().expect("validated nonempty SVG keys");
        if end > last_frame {
            frames.push((end, last_value));
        }
        quantized |= (f64::from(end) - (begin + duration) * fps).abs() > 1e-7;
        Ok(Self {
            mode,
            base: [0.0, 0.0],
            frames,
            discrete,
            freeze,
            quantized,
            layers: Vec::new(),
        })
    }

    fn fields(&self) -> &'static [&'static str] {
        match self.mode {
            Mode::Opacity => &["opacity"],
            Mode::X => &["x"],
            Mode::Y => &["y"],
            Mode::Translate => &["x", "y"],
        }
    }

    fn keys(&self, layer: &Layer) -> Result<Vec<Keyframe>, String> {
        let mut frames = self.frames.clone();
        let (base, delta) = match self.mode {
            Mode::X => (self.base, [layer.x - self.base[0], 0.0]),
            Mode::Y => (self.base, [layer.y - self.base[0], 0.0]),
            Mode::Translate => (self.base, [layer.x - self.base[0], layer.y - self.base[1]]),
            Mode::Opacity => ([layer.opacity, 0.0], [0.0, 0.0]),
        };
        let start = frames[0].0;
        if !self.freeze {
            let (end, final_value) = frames.pop().expect("validated SVG end frame");
            if !self.discrete {
                let (from, value) = *frames.last().expect("validated preceding SVG key");
                if end > from + 1 {
                    let amount = f64::from(end - from - 1) / f64::from(end - from);
                    frames.push((
                        end - 1,
                        [
                            value[0] + (final_value[0] - value[0]) * amount,
                            value[1] + (final_value[1] - value[1]) * amount,
                        ],
                    ));
                }
            }
            frames.push((end, base));
        }
        if start > 0 {
            frames.insert(0, (0, base));
        }
        let mut output = Vec::with_capacity(frames.len());
        for (index, (frame, value)) in frames.iter().enumerate() {
            let hold = self.discrete
                || start > 0 && *frame < start
                || !self.freeze && index + 2 == frames.len();
            let mut key = json!({"frame":frame});
            for (component, field) in self.fields().iter().enumerate() {
                key[*field] = json!(value[component] + delta[component]);
                if hold {
                    key["easing"][*field] = json!("hold");
                }
            }
            output.push(serde_json::from_value(key).map_err(|error| error.to_string())?);
        }
        Ok(output)
    }
}

fn value(raw: &str, mode: Mode) -> Result<[f64; 2], String> {
    let units = raw
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .map(numeric)
        .collect::<Result<Vec<_>, _>>()?;
    match (mode, units.as_slice()) {
        (Mode::Opacity, [value]) if (0.0..=1.0).contains(value) => Ok([*value, 0.0]),
        (Mode::X | Mode::Y | Mode::Translate, [value]) => Ok([*value, 0.0]),
        (Mode::Translate, [x, y]) => Ok([*x, *y]),
        _ => Err("Unsupported SVG animation key value.".into()),
    }
}

fn clock(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let seconds = if let Some(value) = text.strip_suffix("ms") {
        numeric(value)? / 1000.0
    } else if let Some(value) = text.strip_suffix('s') {
        numeric(value)?
    } else {
        numeric(text)?
    };
    if seconds < 0.0 {
        return Err("Negative SVG animation time is omitted.".into());
    }
    Ok(seconds)
}

fn numeric(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && value.abs() <= 1e6)
        .ok_or_else(|| "SVG animation requires bounded numerical values.".into())
}

fn frame_number(time: f64) -> Result<u32, String> {
    if !(0.0..f64::from(MAX_IMPORTED_FRAMES)).contains(&time.round()) {
        return Err("SVG animation exceeds the supported native frame range.".into());
    }
    Ok(time.round() as u32)
}
