use std::fmt::Write as _;

use roxmltree::Node;

use super::{DRAWING, RELATIONS, XML, art, part_type};
use crate::docs::{
    SOFT_LINE_BREAK,
    slides::{
        masters::{Align, Vertical},
        media::table::{Cell, CellTextStyle, Table, TablePreset, TableStyle},
    },
};

pub(super) const URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";
const ACCENT: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
const GRID: &str = "{5940675A-B579-460E-94D1-54222C63F5DA}";
const NONE: &str = "{2D5ABB26-0587-4C30-8999-92F81FD0307C}";
const EMU: f64 = 12_700.0;

pub(super) fn write_styles(
    rels: &mut String,
    types: &mut String,
    write: &mut impl FnMut(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    let path = "ppt/tableStyles.xml";
    let _ = write!(
        rels,
        "<Relationship Id=\"rIdTableStyles\" Type=\"{RELATIONS}/tableStyles\" Target=\"tableStyles.xml\"/>"
    );
    part_type(
        types,
        path,
        "application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml",
    );
    write(
        path,
        &format!("{XML}<a:tblStyleLst xmlns:a=\"{DRAWING}\" def=\"{ACCENT}\"/>"),
    )
}

pub(super) fn write_table(
    xml: &mut String,
    table: &Table,
    id: &str,
    shape: usize,
    name: &str,
    click: &str,
    [x, y, w, h]: [u32; 4],
) -> Result<(), String> {
    let _ = write!(
        xml,
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{shape}\" name=\"LirisMedia:{id}\" descr=\"{name}\"{click}<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></p:xfrm><a:graphic><a:graphicData uri=\"{URI}\"><a:tbl><a:tblPr firstRow=\"{}\" bandRow=\"{}\"><a:tableStyleId>{}</a:tableStyleId></a:tblPr><a:tblGrid>",
        u8::from(table.style.header_row),
        u8::from(table.style.banded_rows),
        match table.style.preset {
            TablePreset::Accent1 => ACCENT,
            TablePreset::Grid => GRID,
            TablePreset::None => NONE,
        }
    );
    for col in rounded_tracks(&table.columns, w) {
        let _ = write!(xml, "<a:gridCol w=\"{col}\"/>");
    }
    xml.push_str("</a:tblGrid>");
    for (row, height) in table.cells.iter().zip(rounded_tracks(&table.rows, h)) {
        let _ = write!(xml, "<a:tr h=\"{height}\">");
        for cell in row {
            write_cell(xml, cell)?;
        }
        xml.push_str("</a:tr>");
    }
    xml.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
    Ok(())
}

fn rounded_tracks(tracks: &[f32], frame: u32) -> impl Iterator<Item = u32> + '_ {
    let mut total = 0.0;
    let mut previous = 0;
    tracks.iter().enumerate().map(move |(index, track)| {
        total += f64::from(*track);
        let edge = if index + 1 == tracks.len() {
            frame
        } else {
            (total * EMU).round() as u32
        };
        let width = edge - previous;
        previous = edge;
        width
    })
}

fn write_cell(xml: &mut String, cell: &Cell) -> Result<(), String> {
    let align = match cell.align {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    };
    let anchor = match cell.vertical {
        Vertical::Top => "t",
        Vertical::Middle => "ctr",
        Vertical::Bottom => "b",
    };
    xml.push_str("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>");
    for paragraph in cell.text.split('\n') {
        let _ = write!(xml, "<a:p><a:pPr algn=\"{align}\"/>");
        for (index, chunk) in paragraph.split(SOFT_LINE_BREAK).enumerate() {
            if index > 0 {
                xml.push_str("<a:br>");
                write_properties(xml, "rPr", &cell.text_style);
                xml.push_str("</a:br>");
            }
            if !chunk.is_empty() {
                xml.push_str("<a:r>");
                write_properties(xml, "rPr", &cell.text_style);
                xml.push_str("<a:t>");
                art::escape(xml, chunk)?;
                xml.push_str("</a:t></a:r>");
            }
        }
        write_properties(xml, "endParaRPr", &cell.text_style);
        xml.push_str("</a:p>");
    }
    let _ = write!(xml, "</a:txBody><a:tcPr anchor=\"{anchor}\">");
    if let Some(fill) = &cell.fill {
        let _ = write!(
            xml,
            "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>",
            &fill[1..]
        );
    }
    xml.push_str("</a:tcPr></a:tc>");
    Ok(())
}

fn write_properties(xml: &mut String, tag: &str, style: &CellTextStyle) {
    if style == &CellTextStyle::default() {
        return;
    }
    let _ = write!(xml, "<a:{tag}");
    if let Some(size) = style.size {
        let _ = write!(xml, " sz=\"{}\"", (size * 100.0).round() as u32);
    }
    if let Some(bold) = style.bold {
        let _ = write!(xml, " b=\"{}\"", u8::from(bold));
    }
    if let Some(italic) = style.italic {
        let _ = write!(xml, " i=\"{}\"", u8::from(italic));
    }
    if let Some(color) = &style.color {
        let _ = write!(
            xml,
            "><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill></a:{tag}>",
            &color[1..]
        );
    } else {
        xml.push_str("/>");
    }
}

fn drawing(node: Node<'_, '_>, name: &str) -> bool {
    matches!(
        node.tag_name().namespace(),
        Some(DRAWING | "http://purl.oclc.org/ooxml/drawingml/main")
    ) && node.tag_name().name() == name
}

fn children<'a, 'i>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(Node::is_element)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    children(node).find(|item| drawing(*item, name))
}

fn attrs(node: Node<'_, '_>, names: &[&str]) -> bool {
    node.attributes()
        .all(|value| value.namespace().is_none() && names.contains(&value.name()))
}

fn yes(value: Option<&str>) -> Result<Option<bool>, String> {
    value
        .map(|v| match v {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err("invalid PowerPoint table boolean setting".into()),
        })
        .transpose()
}

pub(super) fn read_table(
    graphic: Node<'_, '_>,
    scale: [f64; 2],
    fallback: Option<&str>,
) -> Result<Table, String> {
    if ((scale[0] / scale[1]) - 1.0).abs() > 0.001 {
        return Err("editable PowerPoint tables require a 16:9 slide layout".into());
    }
    let mut nodes = children(graphic);
    let table = nodes
        .next()
        .filter(|item| drawing(*item, "tbl"))
        .ok_or("PowerPoint table graphic lacks a table")?;
    if nodes.next().is_some() || !attrs(table, &[]) {
        return Err("unsupported content in PowerPoint table graphic".into());
    }
    let mut rows = children(table).peekable();
    let style = if rows.peek().is_some_and(|item| drawing(*item, "tblPr")) {
        read_style(rows.next().expect("table properties"), fallback)?
    } else {
        TableStyle {
            preset: read_preset(fallback)?,
            ..TableStyle::default()
        }
    };
    let grid = rows
        .next()
        .filter(|item| drawing(*item, "tblGrid"))
        .ok_or("PowerPoint table lacks its column grid")?;
    let mut columns = Vec::new();
    for column in children(grid) {
        if columns.len() == 16
            || !drawing(column, "gridCol")
            || !attrs(column, &["w"])
            || children(column).next().is_some()
        {
            return Err(
                "unsupported PowerPoint table column grid; at most 16 plain tracks are editable"
                    .into(),
            );
        }
        columns.push(point(column, "w", scale[0])?);
    }
    let mut heights = Vec::new();
    let mut cells = Vec::new();
    for row in rows {
        if heights.len() == 24 || !drawing(row, "tr") || !attrs(row, &["h"]) {
            return Err(
                "unsupported PowerPoint table row; at most 24 plain tracks are editable".into(),
            );
        }
        heights.push(point(row, "h", scale[1])?);
        let mut row_cells = Vec::new();
        for cell in children(row) {
            if row_cells.len() == columns.len() || !drawing(cell, "tc") {
                return Err("PowerPoint table must be a rectangular set of cells".into());
            }
            row_cells.push(read_cell(cell, scale[1] * EMU)?);
        }
        if row_cells.len() != columns.len() {
            return Err("PowerPoint table cell counts must match its column grid".into());
        }
        cells.push(row_cells);
    }
    Ok(Table {
        columns,
        rows: heights,
        cells,
        style,
    })
}

fn point(node: Node<'_, '_>, attr: &str, scale: f64) -> Result<f32, String> {
    let size = node
        .attribute(attr)
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|size| *size > 0)
        .ok_or("invalid PowerPoint table track extent")?;
    Ok((f64::from(size) * scale) as f32)
}

fn read_preset(value: Option<&str>) -> Result<TablePreset, String> {
    Ok(match value.filter(|id| !id.is_empty()) {
        None => TablePreset::Accent1,
        Some(id) if id.eq_ignore_ascii_case(ACCENT) => TablePreset::Accent1,
        Some(id) if id.eq_ignore_ascii_case(GRID) => TablePreset::Grid,
        Some(id) if id.eq_ignore_ascii_case(NONE) => TablePreset::None,
        _ => {
            return Err(
                "unsupported PowerPoint table style; use default Accent 1, Grid or No Style".into(),
            );
        }
    })
}

fn read_style(node: Node<'_, '_>, fallback: Option<&str>) -> Result<TableStyle, String> {
    for name in ["lastRow", "firstCol", "lastCol", "bandCol"] {
        if yes(node.attribute(name))? == Some(true) {
            return Err(format!(
                "unsupported PowerPoint table style option {name}; use header row or banded rows"
            ));
        }
    }
    if !attrs(
        node,
        &[
            "firstRow", "bandRow", "lastRow", "firstCol", "lastCol", "bandCol",
        ],
    ) {
        return Err("unsupported PowerPoint table style properties".into());
    }
    let mut items = children(node);
    let id = if let Some(item) = items.next() {
        if !drawing(item, "tableStyleId")
            || children(item).next().is_some()
            || items.next().is_some()
        {
            return Err(
                "inline or custom PowerPoint table style definitions are unsupported".into(),
            );
        }
        item.text().map(str::trim).or(fallback)
    } else {
        fallback
    };
    Ok(TableStyle {
        header_row: yes(node.attribute("firstRow"))?.unwrap_or(false),
        banded_rows: yes(node.attribute("bandRow"))?.unwrap_or(false),
        preset: read_preset(id)?,
    })
}

fn read_cell(node: Node<'_, '_>, scale: f64) -> Result<Cell, String> {
    if !attrs(node, &[]) {
        return Err("merged, spanned or irregular PowerPoint table cells are unsupported".into());
    }
    let mut parts = children(node);
    let body = parts
        .next()
        .filter(|item| drawing(*item, "txBody"))
        .ok_or("PowerPoint table cell lacks its text body")?;
    let mut cell = read_body(body, scale)?;
    if let Some(props) = parts.next() {
        if !drawing(props, "tcPr")
            || parts.next().is_some()
            || !attrs(props, &["anchor", "marL", "marR", "marT", "marB"])
        {
            return Err("unsupported PowerPoint table cell orientation or properties".into());
        }
        for (name, standard) in [
            ("marL", "91440"),
            ("marR", "91440"),
            ("marT", "45720"),
            ("marB", "45720"),
        ] {
            if props.attribute(name).is_some_and(|value| value != standard) {
                return Err("custom PowerPoint table cell margins are unsupported".into());
            }
        }
        cell.vertical = match props.attribute("anchor") {
            None | Some("t") => Vertical::Top,
            Some("ctr") => Vertical::Middle,
            Some("b") => Vertical::Bottom,
            _ => return Err("unsupported PowerPoint table cell vertical alignment".into()),
        };
        let mut styles = children(props);
        if let Some(fill) = styles.next() {
            if !drawing(fill, "solidFill") || styles.next().is_some() {
                return Err(
                    "custom borders or non-solid PowerPoint table cell fills are unsupported"
                        .into(),
                );
            }
            cell.fill = Some(rgb(fill, "cell fill")?);
        }
    }
    Ok(cell)
}

fn read_body(node: Node<'_, '_>, scale: f64) -> Result<Cell, String> {
    let mut cell = Cell::default();
    let mut alignment = None;
    let mut style = None;
    let mut paragraph_count = 0;
    for part in children(node) {
        if drawing(part, "bodyPr") || drawing(part, "lstStyle") {
            if !attrs(part, &[]) || children(part).next().is_some() {
                return Err("custom PowerPoint table text body properties are unsupported".into());
            }
            continue;
        }
        if !drawing(part, "p") || !attrs(part, &[]) {
            return Err("unsupported content in PowerPoint table cell text".into());
        }
        if paragraph_count > 0 {
            cell.text.push('\n');
        }
        paragraph_count += 1;
        let props = child(part, "pPr");
        let align = match props.and_then(|properties| properties.attribute("algn")) {
            None | Some("l") => Align::Left,
            Some("ctr") => Align::Center,
            Some("r") => Align::Right,
            _ => return Err("unsupported PowerPoint table cell horizontal alignment".into()),
        };
        uniform(&mut alignment, align, "mixed paragraph alignment")?;
        let mut default = CellTextStyle::default();
        if let Some(props) = props {
            if !attrs(props, &["algn"]) || children(props).any(|item| !drawing(item, "defRPr")) {
                return Err("unsupported PowerPoint table paragraph properties".into());
            }
            if let Some(properties) = child(props, "defRPr") {
                read_format(properties, &mut default, scale)?;
            }
        }
        let mut has_text = false;
        for item in children(part) {
            if drawing(item, "pPr") {
                continue;
            }
            let mut effective = default.clone();
            if drawing(item, "endParaRPr") {
                read_format(item, &mut effective, scale)?;
                if !has_text || effective != default {
                    uniform(&mut style, effective, "mixed text styles")?;
                }
                continue;
            }
            if !drawing(item, "r") && !drawing(item, "br") {
                return Err(
                    "PowerPoint table cell supports editable text and line breaks only".into(),
                );
            }
            if !attrs(item, &[])
                || children(item).any(|node| !drawing(node, "rPr") && !drawing(node, "t"))
            {
                return Err("unsupported PowerPoint table text run".into());
            }
            if let Some(properties) = child(item, "rPr") {
                read_format(properties, &mut effective, scale)?;
            }
            if drawing(item, "br") {
                if child(item, "t").is_some() {
                    return Err("invalid PowerPoint table line break".into());
                }
                cell.text.push(SOFT_LINE_BREAK);
            } else {
                let leaf = child(item, "t")
                    .filter(|leaf| children(*leaf).next().is_none())
                    .ok_or("PowerPoint table text run lacks plain text")?;
                if let Some(text) = leaf.text() {
                    cell.text.push_str(text);
                }
            }
            has_text = true;
            uniform(&mut style, effective, "mixed text styles")?;
        }
        if !has_text && child(part, "endParaRPr").is_none() {
            uniform(&mut style, default, "mixed text styles")?;
        }
        if cell.text.len() > 1024 {
            return Err("PowerPoint table cell text exceeds 1024 bytes".into());
        }
    }
    cell.align = alignment.unwrap_or_default();
    cell.text_style = style.unwrap_or_default();
    Ok(cell)
}

fn uniform<T: PartialEq>(setting: &mut Option<T>, value: T, name: &str) -> Result<(), String> {
    if setting.as_ref().is_some_and(|current| *current != value) {
        return Err(format!(
            "PowerPoint table cells with {name} are unsupported"
        ));
    }
    *setting = Some(value);
    Ok(())
}

fn read_format(node: Node<'_, '_>, style: &mut CellTextStyle, scale: f64) -> Result<(), String> {
    if !attrs(node, &["sz", "b", "i", "lang", "dirty", "smtClean"]) {
        return Err("unsupported PowerPoint table text formatting; use font size, bold, italic or RGB text color".into());
    }
    if let Some(size) = node.attribute("sz") {
        style.size = Some(
            size.parse::<u32>()
                .map_err(|_| "invalid PowerPoint table font size")? as f32
                * scale as f32
                / 100.0,
        );
    }
    if let Some(bold) = yes(node.attribute("b"))? {
        style.bold = Some(bold);
    }
    if let Some(italic) = yes(node.attribute("i"))? {
        style.italic = Some(italic);
    }
    let mut parts = children(node);
    if let Some(fill) = parts.next() {
        if !drawing(fill, "solidFill") || parts.next().is_some() {
            return Err("unsupported PowerPoint table text font, fill or text decoration".into());
        }
        style.color = Some(rgb(fill, "text color")?);
    }
    Ok(())
}

fn rgb(node: Node<'_, '_>, label: &str) -> Result<String, String> {
    let mut colors = children(node);
    let value = colors
        .next()
        .filter(|item| drawing(*item, "srgbClr") && children(*item).next().is_none())
        .and_then(|item| item.attribute("val"))
        .filter(|value| value.len() == 6 && value.bytes().all(|v| v.is_ascii_hexdigit()));
    if let Some(value) = value
        && colors.next().is_none()
    {
        return Ok(format!("#{}", value.to_ascii_lowercase()));
    }
    Err(format!(
        "PowerPoint table {label} needs an unmodified solid RGB color"
    ))
}
