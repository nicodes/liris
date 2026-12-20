use std::collections::HashSet;

use roxmltree::Node;

use super::{
    Package, RELATIONS, STRICT_REL, allow_children, attribute, is_a, is_p, parse_xml, rel_id,
    required_child,
};
use crate::docs::slides::{
    media::{
        Chart, ChartKind, Content, DECK_FRAME_COUNT, DECK_PIXELS, FRAME_COUNT, Legend, Object,
        Picture, SLIDE_PIXELS, Series, image_info, image_pixels,
    },
    pptx::{media::CHART_NS, table},
};

pub(super) fn slide_shapes<'a, 'b>(
    root: Node<'a, 'b>,
) -> Result<impl Iterator<Item = Node<'a, 'b>>, String> {
    let slide = required_child(root, "cSld")?;
    allow_children(slide, &["bg", "spTree"])?;
    let tree = required_child(slide, "spTree")?;
    allow_children(tree, &["nvGrpSpPr", "grpSpPr", "sp", "pic", "graphicFrame"])?;
    Ok(tree.children().filter(|child| {
        child.is_element() && !is_p(*child, "nvGrpSpPr") && !is_p(*child, "grpSpPr")
    }))
}

pub(super) fn reject_links(root: Node<'_, '_>) -> Result<(), String> {
    check_links(root, "")
}

pub(super) fn check_links(root: Node<'_, '_>, owner: &str) -> Result<(), String> {
    if root.descendants().any(|item| {
        (is_a(item, "hlinkClick") && !super::links::is_click(item, owner))
            || is_a(item, "hlinkMouseOver")
            || item.attributes().any(|a| {
                matches!(a.namespace(), Some(RELATIONS | STRICT_REL))
                    && !(super::links::is_click(item, owner) && a.name() == "id")
            })
    }) {
        return Err("unsupported linked object or active content in PowerPoint".into());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct ReadBudget {
    count: usize,
    slide_count: usize,
    pixels: u64,
    slide_pixels: u64,
    av_count: usize,
    av_bytes: usize,
    table_default: Option<Option<String>>,
}

impl ReadBudget {
    pub(super) fn next_slide(&mut self) {
        self.slide_count = 0;
        self.slide_pixels = 0;
    }

    fn object(&mut self) -> Result<(), String> {
        self.count += 1;
        self.slide_count += 1;
        if self.count > DECK_FRAME_COUNT || self.slide_count > FRAME_COUNT {
            return Err("PowerPoint media exceeds the slide or deck object limit".into());
        }
        Ok(())
    }

    pub(super) fn clip(&mut self, bytes: usize) -> Result<(), String> {
        self.av_count += 1;
        self.av_bytes += bytes;
        if self.av_count > 64 || self.av_bytes > crate::docs::slides::playback::av::MAX_DECK_BYTES {
            return Err("PowerPoint exceeds 64 clips or 12 MiB of audiovisual assets".into());
        }
        Ok(())
    }

    fn image(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (_, size) = image_info(bytes)?;
        let count = image_pixels(size);
        self.slide_pixels += count;
        self.pixels += count;
        if self.slide_pixels > SLIDE_PIXELS || self.pixels > DECK_PIXELS {
            return Err("PowerPoint media exceeds the slide or deck pixel budget".into());
        }
        Ok(())
    }
}

pub(super) fn read_object(
    package: &mut Package<'_>,
    slide: &str,
    object: Node<'_, '_>,
    scale: [f64; 2],
    budget: &mut ReadBudget,
) -> Result<Object, String> {
    budget.object()?;
    let image = is_p(object, "pic");
    let rectangle = is_p(object, "sp");
    let properties = required_child(
        required_child(
            object,
            if image {
                "nvPicPr"
            } else if rectangle {
                "nvSpPr"
            } else {
                "nvGraphicFramePr"
            },
        )?,
        "cNvPr",
    )?;
    let shape: u32 = attribute(properties, "id")?
        .parse()
        .map_err(|_| "invalid PowerPoint artwork shape ID")?;
    let declared = properties.attribute("name").unwrap_or("");
    let id = declared
        .strip_prefix("LirisMedia:")
        .filter(|id| crate::valid_layer_id(id))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("object-{shape}"));
    let name = properties.attribute("descr").unwrap_or(declared).to_owned();
    let (transform, content) = if image {
        allow_children(object, &["nvPicPr", "blipFill", "spPr", "style"])?;
        let definition = required_child(object, "blipFill")?;
        let blip = definition
            .children()
            .find(|n| is_a(*n, "blip"))
            .ok_or("PowerPoint picture lacks an image reference")?;
        let embed = relation_attribute(blip, "embed")?;
        check_relations(object, blip, "embed")?;
        let target = package.relations(slide)?.get(embed, "image")?.to_owned();
        let media = read_picture(package, &target, budget)?;
        if definition.children().any(|node| is_a(node, "tile")) {
            return Err("tiled PowerPoint pictures are unsupported".into());
        }

        let mut crop = [0.0; 4];
        if let Some(rect) = definition.children().find(|n| is_a(*n, "srcRect")) {
            for (index, key) in ["l", "t", "r", "b"].iter().enumerate() {
                crop[index] = rect.attribute(*key).map_or(Ok(0.0), read_percent)?;
            }
        }
        let shape = required_child(object, "spPr")?;
        if shape
            .children()
            .any(|n| is_a(n, "prstGeom") && n.attribute("prst") != Some("rect"))
        {
            return Err("nonrectangular picture frames are unsupported".into());
        }
        if blip
            .children()
            .any(|n| n.is_element() && !is_a(n, "extLst"))
        {
            return Err("PowerPoint picture effects are unsupported".into());
        }
        let xfrm = shape
            .children()
            .find(|n| is_a(*n, "xfrm"))
            .ok_or("PowerPoint picture lacks a frame")?;
        (xfrm, Content::Image { image: media, crop })
    } else if rectangle {
        check_links(object, "shape")?;
        allow_children(object, &["nvSpPr", "spPr", "style", "txBody"])?;
        if object
            .descendants()
            .any(|n| is_a(n, "effectLst") || is_a(n, "effectDag"))
            || !super::read_text(object, 1024)?.is_empty()
        {
            return Err("PowerPoint shapes support unadorned solid rectangles".into());
        }
        let props = required_child(object, "spPr")?;
        let child = |tag| props.children().find(|n| is_a(*n, tag));
        let xfrm = child("xfrm").ok_or("PowerPoint rectangle lacks a frame")?;
        if child("prstGeom").is_none_or(|n| n.attribute("prst") != Some("rect"))
            || !child("ln").is_some_and(|n| n.children().any(|c| is_a(c, "noFill")))
            || props.children().filter(Node::is_element).any(|n| {
                !["xfrm", "prstGeom", "solidFill", "ln"]
                    .into_iter()
                    .any(|name| is_a(n, name))
            })
        {
            return Err("PowerPoint shapes support axis-aligned rectangles with no stroke".into());
        }
        let rgb = child("solidFill")
            .and_then(|n| n.first_element_child())
            .filter(|n| is_a(*n, "srgbClr") && n.first_element_child().is_none())
            .and_then(|n| n.attribute("val"))
            .ok_or("PowerPoint rectangle requires a solid RGB fill")?;
        (
            xfrm,
            Content::Rectangle {
                fill: format!("#{rgb}"),
            },
        )
    } else {
        if object.children().filter(Node::is_element).any(|child| {
            !is_p(child, "nvGraphicFramePr") && !is_p(child, "xfrm") && !is_a(child, "graphic")
        }) {
            return Err("unsupported content in PowerPoint chart frame".into());
        }
        let graphic = object
            .children()
            .find(|n| is_a(*n, "graphic"))
            .ok_or("PowerPoint chart lacks graphic data")?;
        let graphic = graphic
            .children()
            .find(|n| is_a(*n, "graphicData"))
            .ok_or("PowerPoint chart lacks graphic data")?;
        if graphic.attribute("uri") == Some(table::URI) {
            check_links(object, "shape")?;
            let fallback = table_default(package, budget)?;
            let table = table::read_table(graphic, scale, fallback)?;
            (required_child(object, "xfrm")?, Content::Table { table })
        } else {
            if graphic.attribute("uri") != Some(CHART_NS) {
                return Err(
                    "PowerPoint slide graphic frame is not a supported chart or table".into(),
                );
            }
            let node = chart_child(graphic, "chart")
                .ok_or("PowerPoint graphic frame lacks a chart reference")?;
            check_relations(object, node, "id")?;
            let target = package
                .relations(slide)?
                .get(rel_id(node)?, "chart")?
                .to_owned();
            let xml = package.read(&target)?;
            let chart = read_chart(package, &target, &xml)?;
            (required_child(object, "xfrm")?, Content::Chart { chart })
        }
    };
    let bounds = read_frame(transform, scale)?;
    let item = Object {
        id,
        name,
        bounds,
        content,
    };
    item.validate()?;
    if let Content::Table { table } = &item.content {
        table.art(item.bounds)?;
    }
    Ok(item)
}

fn table_default<'a>(
    package: &mut Package<'_>,
    budget: &'a mut ReadBudget,
) -> Result<Option<&'a str>, String> {
    if budget.table_default.is_none() {
        let target = package
            .relations(&package.main)?
            .one("tableStyles")?
            .map(str::to_owned);
        budget.table_default = Some(if let Some(target) = target {
            let xml = package.read(&target)?;
            let sheet = parse_xml(&xml)?;
            let root = sheet.root_element();
            if !is_a(root, "tblStyleLst") || root.children().any(|item| item.is_element()) {
                return Err("custom PowerPoint table style definitions are unsupported".into());
            }
            root.attribute("def").map(str::to_owned)
        } else {
            None
        });
    }
    Ok(budget.table_default.as_ref().and_then(Option::as_deref))
}

fn check_relations(root: Node<'_, '_>, allowed: Node<'_, '_>, key: &str) -> Result<(), String> {
    if root.descendants().any(|item| {
        item.attributes().any(|a| {
            matches!(a.namespace(), Some(RELATIONS | STRICT_REL))
                && (item != allowed || a.name() != key)
                && !(super::links::is_click(item, "shape") && a.name() == "id")
        })
    }) {
        return Err("unsupported linked object or active content in PowerPoint".into());
    }
    Ok(())
}

pub(super) fn read_picture(
    package: &mut Package<'_>,
    path: &str,
    budget: &mut ReadBudget,
) -> Result<Picture, String> {
    let bytes = package.image(path)?;
    budget.image(&bytes)?;
    let picture = Picture::from_bytes(&bytes)?;
    let path = path.to_ascii_lowercase();
    let jpeg = path.ends_with(".jpeg") || path.ends_with(".jpg");
    if jpeg != (picture.kind().extension() == "jpeg") {
        return Err("PowerPoint image type does not match its internal extension".into());
    }
    Ok(picture)
}

pub(super) fn relation_attribute<'a>(node: Node<'a, '_>, name: &str) -> Result<&'a str, String> {
    node.attribute((RELATIONS, name))
        .or_else(|| node.attribute((STRICT_REL, name)))
        .ok_or_else(|| format!("PowerPoint shape is missing r:{name}"))
}

fn read_percent(value: &str) -> Result<f32, String> {
    let (raw, divisor) = value
        .strip_suffix('%')
        .map_or((value, 100_000.0), |v| (v, 100.0));
    raw.parse::<f32>()
        .map(|v| v / divisor)
        .map_err(|_| "invalid PowerPoint crop fraction".into())
}

pub(super) fn read_frame(node: Node<'_, '_>, scale: [f64; 2]) -> Result<[f32; 4], String> {
    if ["rot", "flipH", "flipV"].into_iter().any(|key| {
        node.attribute(key)
            .is_some_and(|v| !matches!(v, "false" | "0"))
    }) {
        return Err("rotated or mirrored PowerPoint slide media is unsupported".into());
    }
    let offset = node
        .children()
        .find(|n| is_a(*n, "off"))
        .ok_or("PowerPoint media lacks a position")?;
    let ext = node
        .children()
        .find(|n| is_a(*n, "ext"))
        .ok_or("PowerPoint media lacks a size")?;
    let point = |node, key, axis: usize| -> Result<f32, String> {
        let number = attribute(node, key)?
            .parse::<i64>()
            .map_err(|_| "invalid PowerPoint media frame")?;
        Ok((number as f64 * scale[axis]) as f32)
    };
    Ok([
        point(offset, "x", 0)?,
        point(offset, "y", 1)?,
        point(ext, "cx", 0)?,
        point(ext, "cy", 1)?,
    ])
}

fn chart_ns(node: Node<'_, '_>, key: &str) -> bool {
    node.has_tag_name((CHART_NS, key))
}
fn chart_child<'a, 'b>(node: Node<'a, 'b>, key: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|n| chart_ns(*n, key))
}
fn need<'a, 'b>(node: Node<'a, 'b>, key: &str) -> Result<Node<'a, 'b>, String> {
    chart_child(node, key).ok_or_else(|| format!("PowerPoint chart lacks {key}"))
}
fn setting<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    chart_child(node, key).and_then(|item| item.attribute("val"))
}

fn read_chart(package: &Package<'_>, path: &str, xml: &str) -> Result<Chart, String> {
    let parsed = parse_xml(xml)?;
    let root = parsed.root_element();
    if !chart_ns(root, "chartSpace") {
        return Err("invalid PowerPoint chart part".into());
    }
    if let Some(external) = chart_child(root, "externalData") {
        check_relations(root, external, "id")?;
        package.relations(path)?.get(rel_id(external)?, "package")?;
    } else {
        reject_links(root)?;
    }
    let chart = need(root, "chart")?;
    let area = need(chart, "plotArea")?;
    let mut plots = area.children().filter(|n| {
        n.tag_name().namespace() == Some(CHART_NS) && n.tag_name().name().ends_with("Chart")
    });
    let plot = plots
        .next()
        .ok_or("PowerPoint chart has no supported plot")?;
    if plots.next().is_some() {
        return Err("combined PowerPoint charts are unsupported".into());
    }
    let kind = match plot.tag_name().name() {
        "barChart"
            if matches!(
                setting(plot, "grouping"),
                None | Some("clustered" | "standard")
            ) =>
        {
            if setting(plot, "barDir") == Some("bar") {
                ChartKind::Bar
            } else {
                ChartKind::Column
            }
        }
        "lineChart" if matches!(setting(plot, "grouping"), None | Some("standard")) => {
            ChartKind::Line
        }
        "areaChart" if matches!(setting(plot, "grouping"), None | Some("standard")) => {
            ChartKind::Area
        }
        _ => {
            return Err(
                "only clustered column, bar, line and area PowerPoint charts are supported".into(),
            );
        }
    };
    let mut categories = None;
    let mut series = Vec::new();
    for entry in plot.children().filter(|n| chart_ns(*n, "ser")) {
        if series.len() >= 8 {
            return Err("PowerPoint chart has too many series".into());
        }
        let title = need(entry, "tx")?;
        let name = chart_child(title, "v")
            .and_then(|n| n.text())
            .map(str::to_owned)
            .map_or_else(
                || points(title, false).map(|v| v.into_iter().next().flatten().unwrap_or_default()),
                Ok,
            )?;
        let names = points(need(entry, "cat")?, false)?
            .into_iter()
            .map(|v| v.unwrap_or_default())
            .collect::<Vec<_>>();
        if categories.as_ref().is_some_and(|prev| prev != &names) {
            return Err("PowerPoint chart series must share category labels".into());
        }
        categories = Some(names);
        let values = points(need(entry, "val")?, true)?
            .into_iter()
            .map(|v| {
                v.filter(|v| !v.is_empty())
                    .map(|v| {
                        v.parse::<f64>()
                            .map_err(|_| "invalid PowerPoint chart value")
                    })
                    .transpose()
            })
            .collect::<Result<Vec<_>, _>>()?;
        series.push(Series { name, values });
    }
    let title = chart_child(chart, "title").map_or_else(String::new, |n| {
        n.descendants()
            .filter(|n| is_a(*n, "t"))
            .filter_map(|n| n.text())
            .collect::<Vec<_>>()
            .join(" ")
    });
    let legend = match chart_child(chart, "legend").and_then(|n| setting(n, "legendPos")) {
        Some("t") => Legend::Top,
        Some("b") => Legend::Bottom,
        Some("l") => Legend::Left,
        Some("r" | "tr") => Legend::Right,
        _ => Legend::None,
    };
    let result = Chart {
        kind,
        title,
        categories: categories.unwrap_or_default(),
        series,
        legend,
        gridlines: chart_child(area, "valAx")
            .is_some_and(|n| chart_child(n, "majorGridlines").is_some()),
        data_labels: chart_child(plot, "dLbls")
            .is_some_and(|n| matches!(setting(n, "showVal"), Some("1" | "true"))),
    };
    result.validate()?;
    Ok(result)
}

fn points(node: Node<'_, '_>, numeric: bool) -> Result<Vec<Option<String>>, String> {
    let tags = if numeric {
        ["numCache", "numLit"]
    } else {
        ["strCache", "strLit"]
    };
    let cache = node
        .descendants()
        .find(|n| tags.iter().any(|tag| chart_ns(*n, tag)))
        .ok_or("PowerPoint chart lacks an editable category or numeric cache")?;
    let count: usize = setting(cache, "ptCount")
        .ok_or("PowerPoint chart has no point count")?
        .parse()
        .map_err(|_| "invalid PowerPoint chart point count")?;
    if !(1..=48).contains(&count) {
        return Err("PowerPoint chart supports 1–48 cached points".into());
    }
    let mut values = vec![None; count];
    let mut seen = HashSet::new();
    for pt in cache.children().filter(|n| chart_ns(*n, "pt")) {
        let index: usize = attribute(pt, "idx")?
            .parse()
            .map_err(|_| "invalid PowerPoint chart point index")?;
        if index >= count || !seen.insert(index) {
            return Err("duplicate or invalid PowerPoint chart point index".into());
        }
        values[index] = Some(need(pt, "v")?.text().unwrap_or("").to_owned());
    }
    Ok(values)
}
