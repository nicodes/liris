use std::collections::{BTreeMap, BTreeSet};

use kurbo::Affine;
use roxmltree::Node;
use serde_json::{Value, json};

use crate::{
    Document, Layer, Matrix,
    timeline::{Keyframe, LayerSpan, symbols::Instance},
};

use super::{
    package::{ProjectXml, safe_path},
    timeline, xml,
};

mod shape;
const NS: &str = "http://ns.adobe.com/xfl/2008/";
const MAX_LAYERS: usize = 96;
const MAX_ELEMENTS: usize = 1800;

pub(super) fn read(
    source: &mut impl ProjectXml,
    ordinal: usize,
) -> Result<(Document, Value), String> {
    let root_bytes = source.part("DOMDocument.xml")?;
    let parsed = xml(&root_bytes)?;
    let root = parsed.root_element();
    required_tag(root, "DOMDocument")?;
    let width = number(root, "width", 550.0)?;
    let height = number(root, "height", 400.0)?;
    if !(1.0..=8192.0).contains(&width) || !(1.0..=8192.0).contains(&height) {
        return Err("XFL stage dimensions must be between 1 and 8192".into());
    }
    let fps = number(root, "frameRate", 24.0)?;
    let mut settings = Settings {
        width,
        height,
        fps,
        warnings: BTreeSet::new(),
        elements: 0,
    };
    let scenes = child(root, "timelines")
        .ok_or("XFL project has no scene timeline")?
        .children()
        .filter(|node| tag(*node) == "DOMTimeline")
        .collect::<Vec<_>>();
    if scenes.len() > 64 {
        return Err("XFL project exceeds the scene limit".into());
    }
    let scene = ordinal
        .checked_sub(1)
        .and_then(|index| scenes.get(index))
        .copied()
        .ok_or_else(|| format!("XFL scene must be from 1 to {}", scenes.len()))?;
    if scenes.len() > 1 {
        settings
            .warnings
            .insert("This import uses the selected Animate scene.");
    }
    if child(root, "media").is_some_and(|media| media.children().any(|node| node.is_element())) {
        settings
            .warnings
            .insert("Source library media outside the editable vector subset is omitted.");
    }
    let mut symbols = BTreeMap::new();
    if let Some(library) = child(root, "symbols") {
        for include in library.children().filter(Node::is_element) {
            required_tag(include, "Include")?;
            let href = required(include, "href")?;
            if !safe_path(href) || !href.ends_with(".xml") {
                return Err("unsafe XFL symbol include".into());
            }
            let bytes = source.part(&format!("LIBRARY/{href}"))?;
            let parsed = xml(&bytes)?;
            let item = parsed.root_element();
            required_tag(item, "DOMSymbolItem")?;
            let name = required(item, "name")?.to_owned();
            if item
                .attribute("symbolType")
                .is_some_and(|kind| kind != "graphic")
            {
                settings
                    .warnings
                    .insert("Movie clip and button symbols use deterministic graphic playback.");
            }
            let timeline = child(item, "timeline")
                .and_then(|node| child(node, "DOMTimeline"))
                .ok_or("XFL symbol lacks a timeline")?;
            let parsed = parse_timeline(timeline, &mut settings)?;
            if symbols.len() >= crate::MAX_SYMBOLS || symbols.insert(name, parsed).is_some() {
                return Err("XFL has too many or duplicate symbol definitions".into());
            }
        }
    }
    let scene = parse_timeline(scene, &mut settings)?;
    let ids = symbols
        .keys()
        .enumerate()
        .map(|(index, name)| (name.clone(), format!("graphic-{}", index + 1)))
        .collect::<BTreeMap<_, _>>();
    let mut sizes = BTreeMap::new();
    for (name, graphic) in &symbols {
        sizes.insert(name.clone(), (graphic.frames, graphic.bounds()));
    }
    let mut document = build(&scene, &mut settings, &ids, &sizes)?;
    let color = root.attribute("backgroundColor").unwrap_or("#ffffff");
    if !crate::valid_hex_paint(color) {
        return Err("invalid XFL stage background".into());
    }
    let mut backdrop = Document::from_svg(&format!(
        "<svg width=\"{width}\" height=\"{height}\"><rect id=\"stage-background\" width=\"{width}\" height=\"{height}\" fill=\"{color}\"/></svg>"
    ))?;
    let mut layer = backdrop.layers.remove(0);
    layer.name = Some("Stage background".into());
    layer.locked = true;
    document.layers.insert(0, layer);
    let mut graphics = Vec::new();
    for (name, graphic) in &symbols {
        let definition = build(graphic, &mut settings, &ids, &sizes)?;
        let (_, bounds) = sizes[name];
        graphics.push((
            ids[name].clone(),
            display_name(name),
            bounds[0],
            bounds[1],
            definition,
        ));
    }
    document.attach_imported_graphics(graphics)?;
    let stats=scene.layers.iter().map(|layer|{
        let frames=layer.frames.iter().enumerate().map(|(index,frame)|{
            let applied=if compatible(frame,layer.frames.get(index+1),width,height){frame.tween}else{Tween::Hold};
            json!({"start":frame.start,"duration":frame.duration,"objects":frame.elements.len(),
                "tween":frame.tween.name(),"editable_tween":applied.name()})
        }).collect::<Vec<_>>();
        json!({"name":layer.name,"visible":layer.visible,"locked":layer.locked,"guide":layer.guide,"keyframes":frames})
    }).collect::<Vec<_>>();
    let report = json!({"scene":ordinal,"scene_count":scenes.len(),"scene_name":scene.name,"width":width,"height":height,
       "fps":fps,"frames":scene.frames,"layers":stats,"symbol_count":symbols.len(),"warnings":settings.warnings});
    Ok((document, report))
}

struct Settings {
    width: f64,
    height: f64,
    fps: f64,
    warnings: BTreeSet<&'static str>,
    elements: usize,
}
type Sizes = BTreeMap<String, (u32, [f64; 2])>;

struct Scene {
    name: String,
    frames: u32,
    layers: Vec<Row>,
}

impl Scene {
    fn bounds(&self) -> [f64; 2] {
        use kurbo::Shape;
        let mut right = 1.0_f64;
        let mut bottom = 1.0_f64;
        for item in self
            .layers
            .iter()
            .flat_map(|row| &row.frames)
            .flat_map(|frame| &frame.elements)
        {
            if let Item::Art(art) = &item.kind {
                let bounds = (Affine::new(item.matrix.0) * art.path.clone()).bounding_box();
                right = right.max(bounds.x1);
                bottom = bottom.max(bounds.y1);
            }
        }
        [right.clamp(1.0, 8192.0), bottom.clamp(1.0, 8192.0)]
    }
}
struct Row {
    source_index: usize,
    guide: bool,
    guide_parent: Option<usize>,
    name: String,
    visible: bool,
    locked: bool,
    frames: Vec<Frame>,
}
struct Frame {
    start: u32,
    duration: u32,
    tween: Tween,
    orient: bool,
    elements: Vec<Object>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tween {
    Hold,
    Classic,
    Shape,
}
impl Tween {
    fn name(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Classic => "classic",
            Self::Shape => "shape",
        }
    }
}
#[derive(Clone)]
struct Object {
    matrix: Matrix,
    alpha: f64,
    kind: Item,
}
#[derive(Clone)]
enum Item {
    Art(shape::Art),
    Graphic {
        name: String,
        offset: u32,
        playback: String,
    },
}

fn parse_timeline(item: Node<'_, '_>, settings: &mut Settings) -> Result<Scene, String> {
    required_tag(item, "DOMTimeline")?;
    let rows = child(item, "layers").ok_or("XFL timeline has no layer list")?;
    let mut frames = 1;
    let mut layers = Vec::new();
    for (source_index, row) in rows.children().filter(Node::is_element).enumerate() {
        required_tag(row, "DOMLayer")?;
        if layers.len() >= MAX_LAYERS {
            return Err("XFL timeline has too many layers".into());
        }
        let name = display_name(row.attribute("name").unwrap_or("Layer"));
        let kind = row.attribute("layerType").unwrap_or("normal");
        match kind {
            "normal" => {}
            "folder" => {
                settings
                    .warnings
                    .insert("XFL folders are flattened into the native layer stack.");
                continue;
            }
            "guide" | "guided" => {}
            _ => {
                return Err(format!(
                    "XFL layer type {kind:?} is outside the editable import subset"
                ));
            }
        }
        let mut keys = Vec::new();
        if let Some(track) = child(row, "frames") {
            for key in track.children().filter(Node::is_element) {
                required_tag(key, "DOMFrame")?;
                let start = integer(key, "index", 0)?;
                let duration = integer(key, "duration", 1)?;
                let end = start
                    .checked_add(duration)
                    .filter(|end| *end <= 4096 && duration > 0)
                    .ok_or("XFL frame extends beyond the import timeline limit")?;
                if keys
                    .last()
                    .is_some_and(|last: &Frame| last.start + last.duration > start)
                {
                    return Err("overlapping or unordered XFL keyframe durations".into());
                }
                frames = frames.max(end);
                if key.attribute("soundName").is_some()
                    || key
                        .descendants()
                        .any(|node| matches!(tag(node), "Actionscript" | "script"))
                {
                    settings
                        .warnings
                        .insert("XFL frame sound and scripts are omitted.");
                }
                if key
                    .attribute("acceleration")
                    .is_some_and(|value| value != "0")
                    || child(key, "tweens").is_some()
                {
                    settings
                        .warnings
                        .insert("XFL custom easing is represented by linear editable keys.");
                }
                if key
                    .attribute("motionTweenRotate")
                    .is_some_and(|value| !matches!(value, "auto" | "none"))
                    || key
                        .attribute("motionTweenRotateTimes")
                        .is_some_and(|value| value != "0")
                {
                    settings.warnings.insert(
                        "Explicit XFL rotation winding uses the shortest editable rotation.",
                    );
                }
                let tween = match key.attribute("tweenType") {
                    None | Some("none") => Tween::Hold,
                    Some("motion")
                        if child(key, "motionObjectXML").is_none()
                            && key.attribute("motionObjectXML").is_none() =>
                    {
                        Tween::Classic
                    }
                    Some("shape") => Tween::Shape,
                    _ => {
                        settings.warnings.insert(
                            "Unsupported XFL motion metadata is represented by held frames.",
                        );
                        Tween::Hold
                    }
                };
                let elements = if let Some(data) = child(key, "elements") {
                    parse_elements(data, Matrix::IDENTITY, settings, 0)?
                } else {
                    Vec::new()
                };
                keys.push(Frame {
                    start,
                    duration,
                    tween,
                    orient: key.attribute("motionTweenOrientToPath") == Some("true"),
                    elements,
                });
            }
        }
        let visible = !matches!(row.attribute("visible"), Some("false" | "0"));
        let locked = matches!(row.attribute("locked"), Some("true" | "1"));
        let guide_parent = if kind == "guided" {
            Some(integer(row, "parentLayerIndex", u32::MAX)? as usize)
        } else {
            None
        };
        layers.push(Row {
            source_index,
            guide: kind == "guide",
            guide_parent,
            name,
            visible,
            locked,
            frames: keys,
        });
    }
    timeline(settings.fps, frames)?;
    // Describe incompatible transitions in the preview before an edit can be saved.
    for row in &layers {
        for (index, frame) in row.frames.iter().enumerate() {
            if frame.tween != Tween::Hold
                && !compatible(
                    frame,
                    row.frames.get(index + 1),
                    settings.width,
                    settings.height,
                )
            {
                settings.warnings.insert(
                    "Some XFL tweens have incompatible artwork or transforms and use held frames.",
                );
            }
        }
    }
    Ok(Scene {
        name: display_name(item.attribute("name").unwrap_or("Scene")),
        frames,
        layers,
    })
}

fn parse_elements(
    container: Node<'_, '_>,
    parent: Matrix,
    settings: &mut Settings,
    depth: usize,
) -> Result<Vec<Object>, String> {
    if depth > 8 {
        return Err("XFL groups exceed the nesting budget".into());
    }
    let mut items = Vec::new();
    for element in container.children().filter(Node::is_element) {
        settings.elements += 1;
        if settings.elements > MAX_ELEMENTS {
            return Err("XFL project exceeds the artwork element limit".into());
        }
        let matrix = parent.compose(matrix(element)?)?;
        let alpha = alpha(element, settings)?;
        match tag(element) {
            "DOMShape" => {
                for art in shape::read(element)? {
                    items.push(Object {
                        matrix,
                        alpha,
                        kind: Item::Art(art),
                    });
                }
            }
            "DOMSymbolInstance" => {
                let name = required(element, "libraryItemName")?.to_owned();
                let offset = integer(element, "firstFrame", 0)?;
                let playback = match element.attribute("loop") {
                    None | Some("loop") => "loop",
                    Some("play once") => "once",
                    Some("single frame") => "hold",
                    _ => return Err("unsupported XFL graphic playback mode".into()),
                };
                items.push(Object {
                    matrix,
                    alpha,
                    kind: Item::Graphic {
                        name,
                        offset,
                        playback: playback.into(),
                    },
                });
            }
            "DOMGroup" => {
                if alpha != 1.0 {
                    settings
                        .warnings
                        .insert("Opacity on XFL artwork groups is omitted.");
                }
                if let Some(members) = child(element, "members") {
                    items.extend(parse_elements(members, matrix, settings, depth + 1)?);
                }
            }
            "DOMBitmapInstance" | "DOMStaticText" | "DOMDynamicText" | "DOMInputText"
            | "DOMVideoInstance" => {
                settings.warnings.insert(
                    "XFL bitmap, text and video objects are omitted from editable vector artwork.",
                );
            }
            other => return Err(format!("unsupported XFL artwork element {other:?}")),
        }
    }
    Ok(items)
}

fn matrix(element: Node<'_, '_>) -> Result<Matrix, String> {
    let Some(data) = child(element, "matrix").and_then(|holder| child(holder, "Matrix")) else {
        return Ok(Matrix::IDENTITY);
    };
    let result = Matrix([
        number(data, "a", 1.0)?,
        number(data, "b", 0.0)?,
        number(data, "c", 0.0)?,
        number(data, "d", 1.0)?,
        number(data, "tx", 0.0)?,
        number(data, "ty", 0.0)?,
    ]);
    result.validate()?;
    Ok(result)
}

fn alpha(element: Node<'_, '_>, settings: &mut Settings) -> Result<f64, String> {
    let Some(data) = child(element, "color").and_then(|holder| child(holder, "Color")) else {
        return Ok(1.0);
    };
    if data
        .attributes()
        .any(|attr| attr.name() != "alphaMultiplier")
    {
        settings
            .warnings
            .insert("XFL color effects other than alpha multiplier are omitted.");
    }
    let alpha = number(data, "alphaMultiplier", 1.0)?;
    if !(0.0..=1.0).contains(&alpha) {
        return Err("XFL alpha is outside 0..1".into());
    }
    Ok(alpha)
}

fn build(
    scene: &Scene,
    settings: &mut Settings,
    names: &BTreeMap<String, String>,
    sizes: &Sizes,
) -> Result<Document, String> {
    let mut document = Document::new_sized(settings.width, settings.height)?;
    let clock = timeline(settings.fps, scene.frames)?;
    document.timeline = Some(clock);
    let mut guides = BTreeMap::new();
    for (index, row) in scene.layers.iter().enumerate().filter(|(_, row)| row.guide) {
        if let Some(item) = static_guide(row) {
            let id = format!("xfl-{}-0-1", index + 1);
            let mut layer = make_layer(&id, item, settings, names, sizes)?;
            layer.name = Some(row.name.clone());
            layer.guide = true;
            layer.visible = row.visible;
            layer.locked = row.locked;
            document.append(layer)?;
            guides.insert(row.source_index, (id, item, row.frames[0].duration));
        } else {
            settings
                .warnings
                .insert("Only static, single-path XFL motion guides are imported.");
        }
    }
    for (row_index, row) in scene
        .layers
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| !row.guide)
    {
        for (index, frame) in row.frames.iter().enumerate() {
            let next = row.frames.get(index + 1);
            let interpolate = compatible(frame, next, settings.width, settings.height);
            for (element_index, item) in frame.elements.iter().enumerate() {
                let id = format!(
                    "xfl-{}-{}-{}",
                    row_index + 1,
                    frame.start,
                    element_index + 1
                );
                let mut layer = make_layer(&id, item, settings, names, sizes)?;
                layer.name = Some(display_name(&format!("{} · {}", row.name, frame.start + 1)));
                layer.visible = row.visible;
                layer.locked = false;
                let mut bind = None;
                layer.span = Some(LayerSpan {
                    start: frame.start,
                    end: frame.start + frame.duration,
                });
                if interpolate && let Some(next) = next {
                    let end = &next.elements[element_index];
                    match frame.tween {
                        Tween::Classic => {
                            layer.x = item.matrix.0[4];
                            layer.y = item.matrix.0[5];
                            layer.transform = None;
                            let start = classic_key(frame.start, item)?;
                            let mut finish = classic_key(next.start, end)?;
                            let first = start.rotation.expect("classic key supplies rotation");
                            let last = finish.rotation.expect("classic key supplies rotation");
                            let distance = (last - first + 180.0).rem_euclid(360.0) - 180.0;
                            finish.rotation = Some(first + distance);
                            layer.keyframes = vec![start, finish];
                            if let Some(parent) = row.guide_parent {
                                if let Some((guide, source, duration)) = guides.get(&parent)
                                    && next.start <= *duration
                                    && guide_endpoints_match(source, item, end)
                                {
                                    bind = Some((guide, next.start));
                                } else {
                                    settings.warnings.insert("XFL guides with unmatched motion endpoints use an editable straight tween.");
                                }
                            }
                        }
                        Tween::Shape => {
                            let start =
                                shape_key(frame.start, item, settings.width, settings.height)?;
                            let finish =
                                shape_key(next.start, end, settings.width, settings.height)?;
                            let Item::Art(art) = &item.kind else {
                                unreachable!("checked shape tween")
                            };
                            let baked = art.transformed(Affine::new(item.matrix.0))?;
                            layer.d = Some(baked.path.to_svg().try_into()?);
                            layer.transform = None;
                            layer.keyframes = vec![start, finish];
                        }
                        Tween::Hold => {}
                    }
                }
                document.append(layer)?;
                if let Some((guide, end)) = bind {
                    let edit=serde_json::from_value(json!({"id":id,"guide":guide,"from":frame.start,"to":end,"orient":frame.orient}))
                        .map_err(|error|error.to_string())?;
                    document.set_motion_path(edit)?;
                }
                document
                    .layers
                    .last_mut()
                    .expect("appended XFL layer")
                    .locked = row.locked;
            }
        }
    }
    Ok(document)
}

fn static_guide(row: &Row) -> Option<&Object> {
    let [frame] = row.frames.as_slice() else {
        return None;
    };
    let [item] = frame.elements.as_slice() else {
        return None;
    };
    let Item::Art(art) = &item.kind else {
        return None;
    };
    let starts = art
        .path
        .elements()
        .iter()
        .filter(|segment| matches!(segment, kurbo::PathEl::MoveTo(_)))
        .count();
    (frame.start == 0 && starts == 1 && art.path.elements().len() <= 128).then_some(item)
}

fn guide_endpoints_match(guide: &Object, from: &Object, to: &Object) -> bool {
    use kurbo::PathEl;
    let Item::Art(art) = &guide.kind else {
        return false;
    };
    let Some(PathEl::MoveTo(first)) = art.path.elements().first() else {
        return false;
    };
    let last = match art.path.elements().last() {
        Some(PathEl::LineTo(point) | PathEl::QuadTo(_, point) | PathEl::CurveTo(_, _, point)) => {
            *point
        }
        Some(PathEl::ClosePath) => *first,
        _ => return false,
    };
    let matrix = Affine::new(guide.matrix.0);
    [matrix * *first, matrix * last]
        .iter()
        .zip([from, to])
        .all(|(point, item)| {
            (point.x - item.matrix.0[4]).abs() < 1e-6 && (point.y - item.matrix.0[5]).abs() < 1e-6
        })
}

fn make_layer(
    id: &str,
    item: &Object,
    settings: &Settings,
    names: &BTreeMap<String, String>,
    sizes: &Sizes,
) -> Result<Layer, String> {
    let (inside, instance) = match &item.kind {
        Item::Art(art) => (art.svg(Affine::IDENTITY), None),
        Item::Graphic {
            name,
            offset,
            playback,
        } => {
            let key = names
                .get(name)
                .ok_or_else(|| format!("XFL references unknown graphic {name:?}"))?;
            let (frames, [width, height]) = sizes[name];
            if *offset >= frames {
                return Err("XFL graphic first-frame offset exceeds its symbol timeline".into());
            }
            (
                format!("<rect width=\"{width}\" height=\"{height}\" fill=\"none\"/>"),
                Some(Instance::imported_graphic(key.clone(), *offset, playback)?),
            )
        }
    };
    let mut doc = Document::from_svg(&format!(
        "<svg width=\"{}\" height=\"{}\">{inside}</svg>",
        settings.width, settings.height
    ))?;
    let mut layer = doc
        .layers
        .pop()
        .ok_or("XFL artwork produced no native geometry")?;
    layer.id = id.into();
    layer.instance = instance;
    layer.transform = (item.matrix != Matrix::IDENTITY).then_some(item.matrix);
    layer.opacity *= item.alpha;
    Ok(layer)
}

fn compatible(frame: &Frame, next: Option<&Frame>, width: f64, height: f64) -> bool {
    let Some(next) = next.filter(|next| {
        frame.start + frame.duration == next.start
            && next.elements.len() == frame.elements.len()
            && !frame.elements.is_empty()
    }) else {
        return false;
    };
    frame
        .elements
        .iter()
        .zip(&next.elements)
        .all(
            |(left, right)| match (&left.kind, &right.kind, frame.tween) {
                (Item::Graphic { name: a, .. }, Item::Graphic { name: b, .. }, Tween::Classic) => {
                    a == b
                        && decomposition(left.matrix).is_some()
                        && decomposition(right.matrix).is_some()
                }
                (Item::Art(a), Item::Art(b), Tween::Shape) => {
                    a.stroke.is_none()
                        && b.stroke.is_none()
                        && a.path.elements().len() == b.path.elements().len()
                        && a.path
                            .elements()
                            .iter()
                            .zip(b.path.elements())
                            .all(|(a, b)| std::mem::discriminant(a) == std::mem::discriminant(b))
                        && shape_key(frame.start, left, width, height).is_ok()
                        && shape_key(next.start, right, width, height).is_ok()
                }
                _ => false,
            },
        )
}

fn classic_key(frame: u32, item: &Object) -> Result<Keyframe, String> {
    let [x, y, rotation, scale_x, scale_y] =
        decomposition(item.matrix).ok_or("XFL classic tween matrix contains shear")?;
    Ok(Keyframe {
        frame,
        x: Some(x),
        y: Some(y),
        opacity: Some(item.alpha),
        rotation: Some(rotation),
        scale_x: Some(scale_x),
        scale_y: Some(scale_y),
        anchor_x: Some(0.0),
        anchor_y: Some(0.0),
        ..Default::default()
    })
}

fn decomposition(matrix: Matrix) -> Option<[f64; 5]> {
    let [a, b, c, d, x, y] = matrix.0;
    let sx = a.hypot(b);
    if sx <= 1e-9 || (a * c + b * d).abs() > sx * c.hypot(d) * 1e-7 {
        return None;
    }
    let sy = (a * d - b * c) / sx;
    (sy.abs() > 1e-9).then_some([x, y, b.atan2(a).to_degrees(), sx, sy])
}

fn shape_key(frame: u32, item: &Object, width: f64, height: f64) -> Result<Keyframe, String> {
    let Item::Art(art) = &item.kind else {
        return Err("XFL shape tween requires path artwork".into());
    };
    let art = art.transformed(Affine::new(item.matrix.0))?;
    let shape = serde_json::from_value(
        json!({"kind":"path","width":width,"height":height,"d":art.path.to_svg(),"fill":art.paint}),
    )
    .map_err(|error| error.to_string())?;
    Ok(Keyframe {
        frame,
        shape: Some(shape),
        opacity: Some(item.alpha * art.alpha),
        ..Default::default()
    })
}

fn display_name(name: &str) -> String {
    let sanitized = name
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(70)
        .collect::<String>();
    if sanitized.is_empty() {
        "Artwork".into()
    } else {
        sanitized
    }
}
pub(super) fn tag<'a>(node: Node<'a, '_>) -> &'a str {
    node.tag_name().name()
}
fn required_tag(node: Node<'_, '_>, expected: &str) -> Result<(), String> {
    if tag(node) == expected && matches!(node.tag_name().namespace(), None | Some(NS)) {
        Ok(())
    } else {
        Err(format!("expected an XFL {expected} element"))
    }
}
pub(super) fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|child| {
        child.is_element()
            && tag(*child) == name
            && matches!(child.tag_name().namespace(), None | Some(NS))
    })
}
pub(super) fn required<'a>(node: Node<'a, '_>, name: &str) -> Result<&'a str, String> {
    node.attribute(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("missing XFL {name}"))
}
pub(super) fn number(node: Node<'_, '_>, name: &str, default: f64) -> Result<f64, String> {
    node.attribute(name)
        .map(|value| {
            value
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && value.abs() <= 1e7)
                .ok_or_else(|| format!("invalid numeric XFL {name}"))
        })
        .transpose()
        .map(|value| value.unwrap_or(default))
}
pub(super) fn integer(node: Node<'_, '_>, name: &str, default: u32) -> Result<u32, String> {
    node.attribute(name)
        .map(|value| {
            value
                .parse::<u32>()
                .map_err(|_| format!("invalid integer XFL {name}"))
        })
        .transpose()
        .map(|value| value.unwrap_or(default))
}
