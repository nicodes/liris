use std::collections::BTreeMap;
use std::fmt::Write as _;

use roxmltree::Node;

use super::super::text;
use crate::docs::report::{ReportPaper, ReportWatermark, WatermarkTypeface};

pub(super) const VML: &str = "urn:schemas-microsoft-com:vml";
pub(super) const OFFICE_VML: &str = "urn:schemas-microsoft-com:office:office";
const SHAPE_PATH: &str = "m0,0l21600,0m0,21600l21600,21600e";
const GEOMETRY_STYLE: [(&str, &str); 7] = [
    ("position", "absolute"),
    ("margin-left", "0"),
    ("margin-top", "0"),
    ("mso-position-horizontal", "center"),
    ("mso-position-vertical", "center"),
    ("mso-position-horizontal-relative", "margin"),
    ("mso-position-vertical-relative", "margin"),
];

pub(super) fn write(
    xml: &mut String,
    watermark: &ReportWatermark,
    paper: &ReportPaper,
) -> Result<(), String> {
    let [width, height] = watermark.dimensions(paper);
    let style = GEOMETRY_STYLE
        .map(|(key, value)| format!("{key}:{value}"))
        .join(";");
    let rotation = if watermark.diagonal {
        "rotation:315;"
    } else {
        ""
    };
    let family = watermark.typeface.word_name();
    let label = text(&watermark.text)?;
    let _ = write!(
        xml,
        r##"<w:r><w:rPr><w:noProof/></w:rPr><w:pict><v:shapetype id="_x0000_t136" coordsize="21600,21600" o:spt="136" path="{SHAPE_PATH}"><v:path textpathok="t"/><v:textpath on="t" fitshape="t"/></v:shapetype><v:shape id="PowerPlusWaterMarkObject1" type="#_x0000_t136" style="{style};width:{width}pt;height:{height}pt;{rotation}z-index:-251654144" o:allowincell="f" fillcolor="{}" stroked="f"><v:fill opacity="{}"/><v:textpath style="font-family:&quot;{family}&quot;;font-size:1pt" string="{label}"/></v:shape></w:pict></w:r>"##,
        watermark.color, watermark.opacity
    );
    Ok(())
}

pub(super) fn read(node: Node<'_, '_>) -> Result<ReportWatermark, String> {
    parse(node).ok_or_else(|| "unsupported DOCX watermark drawing; expected a centered, unlinked text watermark behind the page".into())
}

fn parse(node: Node<'_, '_>) -> Option<ReportWatermark> {
    if node.attributes().len() != 0 {
        return None;
    }
    let [kind, shape] = two_elements(node)?;
    if !kind.has_tag_name((VML, "shapetype"))
        || !attrs_match(
            kind,
            &[
                (None, "id", "_x0000_t136"),
                (None, "coordsize", "21600,21600"),
                (Some(OFFICE_VML), "spt", "136"),
                (None, "path", SHAPE_PATH),
            ],
        )
    {
        return None;
    }
    let [path, textpath] = two_elements(kind)?;
    if !leaf(path, "path", &[(None, "textpathok", "t")])
        || !leaf(
            textpath,
            "textpath",
            &[(None, "on", "t"), (None, "fitshape", "t")],
        )
        || !shape.has_tag_name((VML, "shape"))
    {
        return None;
    }
    let id = shape.attribute("id")?;
    let suffix = id.strip_prefix("PowerPlusWaterMarkObject")?;
    if suffix.is_empty() || suffix.len() > 8 || !suffix.bytes().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let style_value = shape.attribute("style")?;
    let color = shape.attribute("fillcolor")?;
    if !attrs_match(
        shape,
        &[
            (None, "id", id),
            (None, "type", "#_x0000_t136"),
            (None, "style", style_value),
            (Some(OFFICE_VML), "allowincell", "f"),
            (None, "fillcolor", color),
            (None, "stroked", "f"),
        ],
    ) {
        return None;
    }
    let mut style = declarations(style_value)?;
    for (key, expected) in GEOMETRY_STYLE {
        if style.remove(key)? != expected {
            return None;
        }
    }
    if style.remove("z-index")?.parse::<i32>().ok()? >= 0 {
        return None;
    }
    let diagonal = match style.remove("rotation") {
        None | Some("0") => false,
        Some("315" | "-45") => true,
        _ => return None,
    };
    let points = |value: &str| value.strip_suffix("pt")?.parse::<f32>().ok();
    let size = [
        points(style.remove("width")?)?,
        points(style.remove("height")?)?,
    ];
    if !style.is_empty() {
        return None;
    }

    let [fill, text] = two_elements(shape)?;
    let opacity = fill.attribute("opacity")?;
    let label = text.attribute("string")?;
    let textstyle = text.attribute("style")?;
    if !leaf(fill, "fill", &[(None, "opacity", opacity)])
        || !leaf(
            text,
            "textpath",
            &[(None, "style", textstyle), (None, "string", label)],
        )
    {
        return None;
    }
    let mut style = declarations(textstyle)?;
    let typeface = match style.remove("font-family")?.trim_matches('"') {
        "DejaVu Sans" => WatermarkTypeface::Sans,
        "Inter" => WatermarkTypeface::Inter,
        _ => return None,
    };
    if style.remove("font-size")? != "1pt" || !style.is_empty() {
        return None;
    }
    let watermark = ReportWatermark {
        text: label.into(),
        color: color.into(),
        diagonal,
        typeface,
        opacity: opacity.parse().ok()?,
        box_points: Some(size),
    };
    watermark.validate().ok()?;
    Some(watermark)
}

fn declarations(source: &str) -> Option<BTreeMap<&str, &str>> {
    let mut fields = BTreeMap::new();
    for declaration in source
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let (name, value) = declaration.split_once(':')?;
        if fields.insert(name.trim(), value.trim()).is_some() {
            return None;
        }
    }
    Some(fields)
}

fn two_elements<'a, 'b>(node: Node<'a, 'b>) -> Option<[Node<'a, 'b>; 2]> {
    if node
        .children()
        .any(|child| child.is_text() && !child.text().unwrap_or("").trim().is_empty())
    {
        return None;
    }
    let mut children = node.children().filter(Node::is_element);
    let result = [children.next()?, children.next()?];
    children.next().is_none().then_some(result)
}

fn attrs_match(node: Node<'_, '_>, expected: &[(Option<&str>, &str, &str)]) -> bool {
    node.attributes().len() == expected.len()
        && node.attributes().all(|attr| {
            expected.iter().any(|&(ns, name, value)| {
                ns == attr.namespace() && name == attr.name() && value == attr.value()
            })
        })
}

fn leaf(node: Node<'_, '_>, name: &str, attrs: &[(Option<&str>, &str, &str)]) -> bool {
    node.has_tag_name((VML, name))
        && attrs_match(node, attrs)
        && node
            .children()
            .all(|child| child.is_text() && child.text().unwrap_or("").trim().is_empty())
}
