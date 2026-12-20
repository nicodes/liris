//! The subset of direct OOXML cell styling supported by the native grid.

use std::collections::BTreeMap;

use super::{Node, child, parse_xml};
use crate::docs::grid::{
    format::{Alignment, CellStyle, NumberFormat},
    highlight::Colors,
};

const MAX_STYLE_RECORDS: usize = 4096;
const MAX_NODES: u32 = 160_000;

#[derive(Default)]
pub(super) struct Styles {
    cells: Vec<CellStyle>,
    pub(super) differential: Vec<Result<Colors, String>>,
}

#[derive(Clone, Default)]
struct Font {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color: Option<String>,
}

#[derive(Default)]
struct Tables {
    fonts: Vec<Font>,
    fills: Vec<Option<String>>,
    number_formats: BTreeMap<u32, String>,
    borders: usize,
}

impl Styles {
    pub(super) fn parse(text: &str, ns: &str) -> Result<Self, String> {
        let xml = parse_xml(text, MAX_NODES)?;
        let root = xml.root_element();
        if !root.has_tag_name((ns, "styleSheet")) {
            return Err("invalid XLSX stylesheet".into());
        }

        let mut number_formats = BTreeMap::new();
        for record in records(root, ns, "numFmts", "numFmt")? {
            let id =
                number_attribute(record, "numFmtId")?.ok_or("missing XLSX number format ID")?;
            let code = record
                .attribute("formatCode")
                .ok_or("missing XLSX number format code")?;
            if number_formats.insert(id, code.to_owned()).is_some() {
                return Err("duplicate XLSX number format ID".into());
            }
        }

        let tables = Tables {
            fonts: records(root, ns, "fonts", "font")?
                .into_iter()
                .map(|node| Font::parse(node, ns))
                .collect::<Result<_, _>>()?,
            fills: records(root, ns, "fills", "fill")?
                .into_iter()
                .map(|node| fill_color(node, ns))
                .collect::<Result<_, _>>()?,
            borders: records(root, ns, "borders", "border")?.len(),
            number_formats,
        };
        let bases = records(root, ns, "cellStyleXfs", "xf")?
            .into_iter()
            .map(|node| tables.cell_style(node, ns, &CellStyle::default()))
            .collect::<Result<Vec<_>, _>>()?;
        let default = CellStyle::default();
        let mut styles = Vec::new();
        for node in records(root, ns, "cellXfs", "xf")? {
            let base = match number_attribute(node, "xfId")? {
                Some(id) => record_at(&bases, id, "cell style")?.unwrap_or(&default),
                None => &default,
            };
            styles.push(tables.cell_style(node, ns, base)?);
        }
        Ok(Self {
            cells: styles,
            differential: super::super::conditional::read_styles(root, ns)?,
        })
    }

    pub(super) fn cell(&self, cell: Node<'_, '_>) -> Result<Option<&CellStyle>, String> {
        let Some(index) = number_attribute(cell, "s")? else {
            return Ok(None);
        };
        Ok(record_at(&self.cells, index, "cell format")?
            .filter(|style| **style != CellStyle::default()))
    }
}

impl Tables {
    fn cell_style(
        &self,
        node: Node<'_, '_>,
        ns: &str,
        base: &CellStyle,
    ) -> Result<CellStyle, String> {
        let mut style = base.clone();
        if let Some(id) = number_attribute(node, "borderId")?
            && id as usize >= self.borders
            && !(id == 0 && self.borders == 0)
        {
            return Err("XLSX border index is out of range".into());
        }
        let apply_font = flag(node, "applyFont")?.unwrap_or(true);
        let apply_fill = flag(node, "applyFill")?.unwrap_or(true);
        let apply_number = flag(node, "applyNumberFormat")?.unwrap_or(true);
        let apply_alignment = flag(node, "applyAlignment")?.unwrap_or(true);
        if let Some(id) = number_attribute(node, "fontId")? {
            let font = record_at(&self.fonts, id, "font")?;
            if apply_font {
                let font = font.cloned().unwrap_or_default();
                style.bold = font.bold;
                style.italic = font.italic;
                style.underline = font.underline;
                style.strike = font.strike;
                style.color = font.color;
            }
        }
        if let Some(id) = number_attribute(node, "fillId")? {
            let fill = record_at(&self.fills, id, "fill")?;
            if apply_fill {
                style.fill = fill.cloned().flatten();
            }
        }
        if let Some(id) = number_attribute(node, "numFmtId")? {
            let code = self.number_formats.get(&id);
            if code.is_none() && id >= 164 {
                return Err("XLSX custom number format ID is missing".into());
            }
            if apply_number {
                style.number_format = NumberFormat::General;
                style.decimals = None;
                style.format_code = None;
                style.xlsx_format_id = None;
                if let Some(code) = code {
                    if let Some((kind, decimals)) = custom_number_format(code) {
                        style.number_format = kind;
                        style.decimals = (decimals != 2).then_some(decimals);
                    } else {
                        style.number_format = NumberFormat::Custom;
                        style.format_code = Some(code.clone());
                    }
                } else if let Some((kind, decimals)) = builtin_number_format(id) {
                    style.number_format = kind;
                    style.decimals = (decimals != 2).then_some(decimals);
                } else if let Some(code) = builtin_code(id) {
                    style.number_format = NumberFormat::Custom;
                    style.format_code = Some(code.into());
                } else if id != 0 {
                    style.number_format = NumberFormat::Custom;
                    style.xlsx_format_id = Some(id as u8);
                }
            }
        }
        if let Some(alignment) = child(node, ns, "alignment")?
            && apply_alignment
        {
            style.align = match alignment.attribute("horizontal") {
                Some("left") => Alignment::Left,
                Some("center") => Alignment::Center,
                Some("right") => Alignment::Right,
                Some(_) => Alignment::Auto,
                None => style.align,
            };
        }
        style.validate()?;
        Ok(style)
    }
}

fn record_at<'a, T>(records: &'a [T], id: u32, kind: &str) -> Result<Option<&'a T>, String> {
    if id == 0 && records.is_empty() {
        return Ok(None);
    }
    records
        .get(id as usize)
        .map(Some)
        .ok_or_else(|| format!("XLSX {kind} index {id} is out of range"))
}

fn records<'a, 'input>(
    root: Node<'a, 'input>,
    ns: &str,
    name: &str,
    item: &str,
) -> Result<Vec<Node<'a, 'input>>, String> {
    let Some(table) = child(root, ns, name)? else {
        return Ok(Vec::new());
    };
    let mut entries = Vec::new();
    for record in table.children().filter(Node::is_element) {
        if entries.len() == MAX_STYLE_RECORDS || !record.has_tag_name((ns, item)) {
            return Err(format!("invalid or excessive XLSX {name} records"));
        }
        entries.push(record);
    }
    if let Some(count) = number_attribute(table, "count")?
        && count as usize != entries.len()
    {
        return Err(format!("XLSX {name} count does not match its records"));
    }
    Ok(entries)
}

fn number_attribute(node: Node<'_, '_>, field: &str) -> Result<Option<u32>, String> {
    node.attribute(field)
        .map(|value| {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(format!("invalid XLSX {field} number"));
            }
            value
                .parse()
                .map_err(|_| format!("invalid XLSX {field} number"))
        })
        .transpose()
}

fn flag(node: Node<'_, '_>, field: &str) -> Result<Option<bool>, String> {
    node.attribute(field)
        .map(|value| match value {
            "1" | "true" => Ok(true),
            "0" | "false" => Ok(false),
            _ => Err(format!("invalid XLSX {field} Boolean")),
        })
        .transpose()
}

impl Font {
    fn parse(node: Node<'_, '_>, ns: &str) -> Result<Self, String> {
        let mark = |name| -> Result<bool, String> {
            match child(node, ns, name)? {
                Some(mark) => Ok(flag(mark, "val")?.unwrap_or(true)),
                None => Ok(false),
            }
        };
        let underline = child(node, ns, "u")?
            .is_some_and(|mark| matches!(mark.attribute("val"), None | Some("single")));
        Ok(Self {
            bold: mark("b")?,
            italic: mark("i")?,
            underline,
            strike: mark("strike")?,
            color: child(node, ns, "color")?
                .map(rgb_color)
                .transpose()?
                .flatten(),
        })
    }
}

fn fill_color(node: Node<'_, '_>, ns: &str) -> Result<Option<String>, String> {
    if let Some(pattern) = child(node, ns, "patternFill")?
        && pattern.attribute("patternType") == Some("solid")
        && let Some(fg) = child(pattern, ns, "fgColor")?
    {
        return rgb_color(fg);
    }
    Ok(None)
}

fn rgb_color(node: Node<'_, '_>) -> Result<Option<String>, String> {
    let Some(rgb) = node.attribute("rgb") else {
        return Ok(None);
    };
    if !matches!(rgb.len(), 6 | 8) || !rgb.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid XLSX RGB color".into());
    }
    if node
        .attribute("tint")
        .is_some_and(|text| text.parse::<f64>().ok() != Some(0.0))
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "#{}",
        rgb[rgb.len() - 6..].to_ascii_uppercase()
    )))
}

fn builtin_number_format(id: u32) -> Option<(NumberFormat, u8)> {
    use NumberFormat::*;
    match id {
        1 => Some((Number, 0)),
        2 => Some((Number, 2)),
        5 | 6 => Some((Currency, 0)),
        7 | 8 => Some((Currency, 2)),
        9 => Some((Percent, 0)),
        10 => Some((Percent, 2)),
        _ => None,
    }
}

fn builtin_code(id: u32) -> Option<&'static str> {
    Some(match id {
        3 => "#,##0",
        4 => "#,##0.00",
        14 => "m/d/yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        _ => return None,
    })
}

fn custom_number_format(code: &str) -> Option<(NumberFormat, u8)> {
    let (kind, digits) = if let Some(number) = code.strip_suffix('%') {
        (NumberFormat::Percent, number.strip_prefix('0')?)
    } else if let Some(number) = [r#""$""#, r"\$", "$"]
        .into_iter()
        .find_map(|prefix| code.strip_prefix(prefix))
        && let Some(number) = number.strip_prefix("#,##0")
    {
        (NumberFormat::Currency, number)
    } else {
        (NumberFormat::Number, code.strip_prefix('0')?)
    };
    let decimals = if digits.is_empty() {
        0
    } else {
        let suffix = digits.strip_prefix('.')?;
        if suffix.is_empty()
            || suffix.len() > usize::from(crate::GRID_MAX_DECIMALS)
            || !suffix.bytes().all(|digit| digit == b'0')
        {
            return None;
        }
        suffix.len() as u8
    };
    Some((kind, decimals))
}
