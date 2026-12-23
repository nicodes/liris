use std::{collections::HashMap, fmt::Write};

use roxmltree::{Node, ParsingOptions};

use super::{OpenRasterInfo, Package};
use crate::{
    Blend, Document, Group, Layer, Matrix, Shape,
    groups::{Hierarchy, Node as Item},
    presentation,
    raster::{Raster, digest},
};

const MAX_ITEMS: usize = 4096;
const MAX_NODES: u32 = 16_384;
const MAX_DEPTH: usize = 64;
const ITEM_ATTRS: &[&str] = &[
    "name",
    "opacity",
    "visibility",
    "edit-locked",
    "composite-op",
    "x",
    "y",
];

pub(super) fn import(xml: &str, package: &mut Package<'_>) -> Result<Document, String> {
    let xml = roxmltree::Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_NODES,
            ..ParsingOptions::default()
        },
    )
    .map_err(|error| format!("invalid OpenRaster stack XML: {error}"))?;
    if xml.descendants().any(|node| node.is_pi()) {
        return Err("OpenRaster stack XML cannot contain processing instructions".into());
    }
    let image = xml.root_element();
    require_element(image, "image")?;
    check_attributes(image, &["w", "h", "version", "xres", "yres", "name"])?;
    if image.attribute("version").is_some_and(|version| {
        !matches!(
            version,
            "0.0.1" | "0.0.2" | "0.0.3" | "0.0.4" | "0.0.5" | "0.0.6"
        )
    }) {
        return Err("unsupported OpenRaster stack version".into());
    }
    let dimension = |key| {
        image
            .attribute(key)
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|&value| value > 0)
            .ok_or_else(|| format!("OpenRaster image {key} must be a positive integer"))
    };
    let mut document = Document::new(dimension("w")?, dimension("h")?)?;
    let resolution = |key| number(image, key, 72.0);
    let info = OpenRasterInfo {
        xres: resolution("xres")?,
        yres: resolution("yres")?,
        name: name(image)?,
    };
    info.validate()?;
    document.openraster = Some(info);
    let stacks = children(image)?;
    let [stack] = stacks.as_slice() else {
        return Err("OpenRaster image must contain one root stack".into());
    };
    let stack = *stack;
    require_element(stack, "stack")?;
    check_attributes(
        stack,
        &[
            "isolation",
            "name",
            "opacity",
            "visibility",
            "composite-op",
            "x",
            "y",
            "edit-locked",
        ],
    )?;
    if !visible(stack)?
        || opacity(stack)? != 1.0
        || blend(stack)? != Blend::Normal
        || locked(stack)?
    {
        return Err("nondefault OpenRaster root stack compositing or locks are unsupported".into());
    }
    isolation(stack)?;
    let mut importer = Importer {
        document,
        package,
        rasters_by_path: HashMap::new(),
        rasters_by_digest: HashMap::new(),
        items: 0,
        group_id: 0,
    };
    importer.stack(stack, offset(stack, [0, 0])?, 0)?;
    importer.document.validate()?;
    Ok(importer.document)
}

struct Importer<'a, 'bytes> {
    document: Document,
    package: &'a mut Package<'bytes>,
    rasters_by_path: HashMap<String, Raster>,
    rasters_by_digest: HashMap<String, Raster>,
    items: usize,
    group_id: usize,
}

impl Importer<'_, '_> {
    fn stack(
        &mut self,
        stack: Node<'_, '_>,
        origin: [i64; 2],
        depth: usize,
    ) -> Result<Vec<String>, String> {
        if depth > MAX_DEPTH {
            return Err(format!("OpenRaster exceeds {MAX_DEPTH} stack levels"));
        }
        let children = children(stack)?;
        let mut members = Vec::with_capacity(children.len());
        // OpenRaster puts the topmost item first; the editable stack stores paint order.
        for child in children.into_iter().rev() {
            self.items += 1;
            if self.items > MAX_ITEMS {
                return Err(format!("OpenRaster exceeds {MAX_ITEMS} layers and groups"));
            }
            members.push(match child.tag_name().name() {
                "layer" if child.tag_name().namespace().is_none() => self.layer(child, origin)?,
                "stack" if child.tag_name().namespace().is_none() => {
                    self.group(child, origin, depth + 1)?
                }
                _ => {
                    return Err(format!(
                        "unsupported OpenRaster element {:?}",
                        child.tag_name().name()
                    ));
                }
            });
        }
        Ok(members)
    }

    fn group(
        &mut self,
        node: Node<'_, '_>,
        origin: [i64; 2],
        depth: usize,
    ) -> Result<String, String> {
        check_item_attributes(node, "isolation")?;
        if locked(node)? {
            return Err("OpenRaster group locks are unsupported".into());
        }
        let mode = blend(node)?;
        let opacity = opacity(node)?;
        let isolated = isolation(node)?;
        if !isolated && (mode != Blend::Normal || opacity != 1.0) {
            return Err(
                "OpenRaster pass-through groups require normal compositing and full opacity".into(),
            );
        }
        self.group_id += 1;
        let id = format!("group-{}", self.group_id);
        let members = self.stack(node, offset(node, origin)?, depth)?;
        if members.is_empty() {
            return Err("OpenRaster nested stack must contain a layer or group".into());
        }
        self.document.groups.push(Group {
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
            object_blend: None,
            id: id.clone(),
            members,
            name: name(node)?,
            visible: visible(node)?,
            opacity,
            transform: Matrix::IDENTITY,
            clip: None,
            frame: None,
            frame_items: Default::default(),
            blend: if isolated { mode } else { Blend::PassThrough },
        });
        Ok(id)
    }

    fn layer(&mut self, node: Node<'_, '_>, origin: [i64; 2]) -> Result<String, String> {
        check_item_attributes(node, "src")?;
        if let Some(child) = children(node)?.first() {
            return Err(format!(
                "unsupported OpenRaster layer content {:?}",
                child.tag_name().name()
            ));
        }
        let path = node
            .attribute("src")
            .ok_or("OpenRaster layer is missing src")?;
        let [x, y] = offset(node, origin)?;
        let x = checked_offset(x)?;
        let y = checked_offset(y)?;
        let display_name = name(node)?;
        let opacity = opacity(node)?;
        let blend = blend(node)?;
        let visible = visible(node)?;
        let locked = locked(node)?;
        let raster = self.raster(path)?;
        let id = format!("layer-{}", self.document.layers.len() + 1);
        let mut layer = raster.into_layer(id.clone(), f64::from(x), f64::from(y));
        layer.name = display_name;
        layer.blend = blend;
        layer.opacity = opacity;
        layer.visible = visible;
        layer.locked = locked;
        self.document.append(layer)?;
        Ok(id)
    }

    fn raster(&mut self, path: &str) -> Result<Raster, String> {
        if let Some(raster) = self.rasters_by_path.get(path) {
            return Ok(raster.clone());
        }
        let bytes = self.package.png(path)?;
        let source = digest(&bytes);
        let raster = if let Some(raster) = self.rasters_by_digest.get(&source) {
            raster.clone()
        } else {
            let raster = self
                .document
                .assets
                .add_ora_png(&bytes)
                .map_err(|error| format!("OpenRaster layer {path:?}: {error}"))?;
            self.rasters_by_digest.insert(source, raster.clone());
            raster
        };
        self.rasters_by_path.insert(path.to_owned(), raster.clone());
        Ok(raster)
    }
}

fn require_element(node: Node<'_, '_>, tag: &str) -> Result<(), String> {
    if node.tag_name().namespace().is_none() && node.has_tag_name(tag) {
        Ok(())
    } else {
        Err(format!("OpenRaster requires a {tag} element"))
    }
}

fn children<'a, 'input>(node: Node<'a, 'input>) -> Result<Vec<Node<'a, 'input>>, String> {
    let mut items = Vec::new();
    for child in node.children() {
        if child.is_element() {
            items.push(child);
        } else if !(child.is_comment() || child.text().is_some_and(|text| text.trim().is_empty())) {
            return Err(format!(
                "unexpected content in OpenRaster {:?}",
                node.tag_name().name()
            ));
        }
    }
    Ok(items)
}

fn check_attributes(node: Node<'_, '_>, names: &[&str]) -> Result<(), String> {
    for attribute in node.attributes() {
        if attribute.namespace().is_some() || !names.contains(&attribute.name()) {
            return Err(format!(
                "unsupported OpenRaster attribute {:?}",
                attribute.name()
            ));
        }
    }
    Ok(())
}

fn check_item_attributes(node: Node<'_, '_>, extra: &str) -> Result<(), String> {
    for attribute in node.attributes() {
        if attribute.namespace().is_some()
            || (attribute.name() != extra && !ITEM_ATTRS.contains(&attribute.name()))
        {
            return Err(format!(
                "unsupported OpenRaster attribute {:?}",
                attribute.name()
            ));
        }
    }
    Ok(())
}

fn name(node: Node<'_, '_>) -> Result<Option<String>, String> {
    node.attribute("name")
        .map(presentation::parse_name)
        .transpose()
        .map(Option::flatten)
}

fn number(node: Node<'_, '_>, key: &str, default: f64) -> Result<f64, String> {
    match node.attribute(key) {
        None => Ok(default),
        Some(value) => value
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("invalid OpenRaster {key} {value:?}")),
    }
}

fn offset(node: Node<'_, '_>, origin: [i64; 2]) -> Result<[i64; 2], String> {
    let value = |key| -> Result<i64, String> {
        Ok(i64::from(
            node.attribute(key)
                .unwrap_or("0")
                .parse::<i32>()
                .map_err(|_| format!("OpenRaster {key} offset must be a signed 32-bit integer"))?,
        ))
    };
    Ok([origin[0] + value("x")?, origin[1] + value("y")?])
}

fn checked_offset(value: i64) -> Result<i32, String> {
    i32::try_from(value)
        .map_err(|_| "OpenRaster accumulated offset exceeds the signed 32-bit range".into())
}

fn opacity(node: Node<'_, '_>) -> Result<f64, String> {
    let opacity = number(node, "opacity", 1.0)?;
    if !(0.0..=1.0).contains(&opacity) {
        return Err("OpenRaster opacity must be between 0 and 1".into());
    }
    Ok(opacity)
}

fn visible(node: Node<'_, '_>) -> Result<bool, String> {
    match node.attribute("visibility") {
        None | Some("visible") => Ok(true),
        Some("hidden") => Ok(false),
        Some(value) => Err(format!("unsupported OpenRaster visibility {value:?}")),
    }
}

fn locked(node: Node<'_, '_>) -> Result<bool, String> {
    match node.attribute("edit-locked") {
        None | Some("false" | "0") => Ok(false),
        Some("true" | "1") => Ok(true),
        Some(value) => Err(format!("invalid OpenRaster edit-locked flag {value:?}")),
    }
}

fn isolation(node: Node<'_, '_>) -> Result<bool, String> {
    match node.attribute("isolation") {
        Some("auto") => Ok(false),
        None | Some("isolate") => Ok(true),
        Some(value) => Err(format!("unsupported OpenRaster isolation {value:?}")),
    }
}

fn blend(node: Node<'_, '_>) -> Result<Blend, String> {
    let value = node.attribute("composite-op").unwrap_or("svg:src-over");
    if value == "svg:src-over" {
        return Ok(Blend::Normal);
    }
    value
        .strip_prefix("svg:")
        .and_then(|mode| Blend::parse_css(mode).ok())
        .ok_or_else(|| format!("unsupported OpenRaster composite operator {value:?}"))
}

type ExportImages<'a> = Vec<(String, &'a [u8])>;

pub(super) fn export(document: &Document) -> Result<(String, ExportImages<'_>), String> {
    document.validate()?;
    if document.has_draw_appearance() {
        return Err("OpenRaster cannot retain Draw vector patterns or live filters; use PNG to render the current appearance".into());
    }
    if document.layers.len() + document.groups.len() > MAX_ITEMS {
        return Err(format!(
            "OpenRaster export exceeds {MAX_ITEMS} layers and groups"
        ));
    }
    let boards = document.artboards();
    if boards.len() != 1
        || boards[0].x != 0.0
        || boards[0].y != 0.0
        || boards[0].width != document.width
        || boards[0].height != document.height
    {
        return Err(
            "OpenRaster export requires one origin-zero artboard matching the document dimensions"
                .into(),
        );
    }
    let (width, height) = (document.width, document.height);
    if width.fract() != 0.0 || height.fract() != 0.0 {
        return Err("OpenRaster requires whole-pixel canvas dimensions".into());
    }
    let hierarchy = Hierarchy::new(document)?;
    let roots = hierarchy.roots(document)?;
    let mut exporter = Exporter {
        document,
        hierarchy,
        images: Vec::new(),
        sources: HashMap::new(),
        xml: String::new(),
    };
    let defaults = OpenRasterInfo::default();
    let info = document.openraster.as_ref().unwrap_or(&defaults);
    let _ = write!(
        exporter.xml,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<image version=\"0.0.6\" w=\"{width}\" h=\"{height}\" xres=\"{}\" yres=\"{}\"",
        info.xres, info.yres
    );
    if let Some(name) = &info.name {
        attribute(&mut exporter.xml, "name", name);
    }
    exporter.xml.push_str("><stack>\n");
    for id in roots.into_iter().rev() {
        exporter.item(id)?;
    }
    exporter.xml.push_str("</stack></image>\n");
    Ok((exporter.xml, exporter.images))
}

struct Exporter<'a> {
    document: &'a Document,
    hierarchy: Hierarchy<'a>,
    images: ExportImages<'a>,
    sources: HashMap<&'a str, usize>,
    xml: String,
}

impl<'a> Exporter<'a> {
    fn item(&mut self, id: &'a str) -> Result<(), String> {
        match self.hierarchy.nodes[id] {
            Item::Layer(index) => self.layer(&self.document.layers[index]),
            Item::Group(index) => self.group(&self.document.groups[index]),
        }
    }

    fn layer(&mut self, layer: &'a Layer) -> Result<(), String> {
        let raster = layer
            .raster
            .as_ref()
            .filter(|_| matches!(layer.kind, Shape::Raster))
            .ok_or_else(|| {
                format!(
                    "OpenRaster export requires raster layers; {:?} is vector artwork",
                    layer.id
                )
            })?;
        if layer.width != f64::from(raster.width) || layer.height != f64::from(raster.height) {
            return Err(format!(
                "OpenRaster cannot export rescaled raster layer {:?}",
                layer.id
            ));
        }
        let Matrix([a, b, c, d, tx, ty]) = layer.transform.unwrap_or(Matrix::IDENTITY);
        if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
            return Err(format!(
                "OpenRaster cannot export affine raster transform on {:?}",
                layer.id
            ));
        }
        let offset = |value: f64| {
            if value.fract() != 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value)
            {
                Err(format!(
                    "OpenRaster requires signed whole-pixel offsets on {:?}",
                    layer.id
                ))
            } else {
                Ok(value as i32)
            }
        };
        let (x, y) = (offset(layer.x + tx)?, offset(layer.y + ty)?);
        if raster.mask.is_some() {
            return Err(
                "OpenRaster cannot preserve a raster layer mask; apply or remove it first".into(),
            );
        }
        if raster.sequence.is_some() {
            return Err("OpenRaster cannot preserve a PNG sequence layer".into());
        }
        let asset = raster.asset.as_str();
        let index = if let Some(&index) = self.sources.get(asset) {
            index
        } else {
            let index = self.images.len();
            let bytes = self
                .document
                .asset_png(asset)
                .ok_or("missing OpenRaster layer asset")?;
            self.images.push((format!("data/layer{index}.png"), bytes));
            self.sources.insert(asset, index);
            index
        };
        self.xml.push_str("<layer");
        presentation(
            &mut self.xml,
            layer.name.as_deref().unwrap_or(&layer.id),
            layer.visible,
            layer.opacity,
            layer.blend,
        );
        let _ = write!(
            self.xml,
            " src=\"{}\" x=\"{x}\" y=\"{y}\"",
            self.images[index].0
        );
        if layer.locked {
            self.xml.push_str(" edit-locked=\"true\"");
        }
        self.xml.push_str("/>\n");
        Ok(())
    }

    fn group(&mut self, group: &'a Group) -> Result<(), String> {
        if group.clip.is_some() || group.transform != Matrix::IDENTITY {
            return Err(format!(
                "OpenRaster does not support masks or transforms on group {:?}",
                group.id
            ));
        }
        if group.blend == Blend::PassThrough && group.opacity != 1.0 {
            return Err(format!(
                "OpenRaster cannot export opacity on pass-through group {:?}",
                group.id
            ));
        }
        self.xml.push_str("<stack");
        presentation(
            &mut self.xml,
            group.name.as_deref().unwrap_or(&group.id),
            group.visible,
            group.opacity,
            group.blend,
        );
        let isolation = if group.blend == Blend::PassThrough {
            "auto"
        } else {
            "isolate"
        };
        let _ = writeln!(self.xml, " isolation=\"{isolation}\">");
        for member in group.members.iter().rev() {
            self.item(member)?;
        }
        self.xml.push_str("</stack>\n");
        Ok(())
    }
}

fn presentation(output: &mut String, name: &str, visible: bool, opacity: f64, blend: Blend) {
    attribute(output, "name", name);
    let visibility = if visible { "visible" } else { "hidden" };
    let composite = match blend {
        Blend::Normal | Blend::PassThrough => "src-over",
        _ => blend.css().expect("CSS blend"),
    };
    let _ = write!(
        output,
        " visibility=\"{visibility}\" opacity=\"{opacity}\" composite-op=\"svg:{composite}\""
    );
}

fn attribute(output: &mut String, key: &str, value: &str) {
    let _ = write!(output, " {key}=\"");
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
    output.push('"');
}
