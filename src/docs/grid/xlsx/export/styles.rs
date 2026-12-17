use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt::Write as _,
};

use super::{MAIN, XML};

const MAX_CELL_FORMATS: usize = 4096;
const DEFAULT_FILL_COUNT: usize = 2;
const MAX_CUSTOM_FILLS: usize = MAX_CELL_FORMATS - DEFAULT_FILL_COUNT;

use super::super::super::{
    format::{Alignment, CellStyle, NumberFormat},
    highlight::Colors,
};

#[derive(Default)]
pub(super) struct Styles<'a> {
    fonts: BTreeMap<(u8, Option<&'a str>), usize>,
    fills: BTreeMap<&'a str, usize>,
    numbers: BTreeMap<(&'a str, u8), usize>,
    formats: BTreeMap<(usize, usize, usize, Option<&'a str>), usize>,
    differential: Vec<&'a Colors>,
}

impl<'a> Styles<'a> {
    pub(super) fn index(&mut self, style: &'a CellStyle) -> Result<usize, String> {
        let marks = [style.bold, style.italic, style.underline, style.strike]
            .into_iter()
            .enumerate()
            .fold(0, |bits, (index, set)| bits | (u8::from(set) << index));
        let font = if marks != 0 || style.color.is_some() {
            let next = self.fonts.len() + 1;
            *self
                .fonts
                .entry((marks, style.color.as_deref()))
                .or_insert(next)
        } else {
            0
        };
        let fill = if let Some(color) = style.fill.as_deref() {
            let next = self.fills.len() + DEFAULT_FILL_COUNT;
            match self.fills.entry(color) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(_) if next >= MAX_CELL_FORMATS => {
                    return Err(format!(
                        "XLSX supports at most {MAX_CUSTOM_FILLS} distinct custom fills"
                    ));
                }
                Entry::Vacant(entry) => *entry.insert(next),
            }
        } else {
            0
        };
        let kind = match style.number_format {
            NumberFormat::General => None,
            NumberFormat::Number => Some("number"),
            NumberFormat::Percent => Some("percent"),
            NumberFormat::Currency => Some("currency"),
        };
        let align = match style.align {
            Alignment::Auto => None,
            Alignment::Left => Some("left"),
            Alignment::Center => Some("center"),
            Alignment::Right => Some("right"),
        };
        let number = kind.map_or(0, |kind| {
            let next = self.numbers.len() + 164;
            *self
                .numbers
                .entry((kind, style.decimals.unwrap_or(2)))
                .or_insert(next)
        });
        if (font, fill, number, align) == (0, 0, 0, None) {
            return Ok(0);
        }
        let next = self.formats.len() + 1;
        let index = *self
            .formats
            .entry((font, fill, number, align))
            .or_insert(next);
        if index >= MAX_CELL_FORMATS {
            return Err(format!(
                "XLSX supports fewer than {MAX_CELL_FORMATS} distinct nondefault cell styles"
            ));
        }
        Ok(index)
    }

    pub(super) fn add_differential(&mut self, colors: &'a Colors) -> usize {
        let index = self.differential.len();
        self.differential.push(colors);
        index
    }

    pub(super) fn xml(&self) -> Option<String> {
        if self.formats.is_empty() && self.differential.is_empty() {
            return None;
        }
        let mut xml = format!(r#"{XML}<styleSheet xmlns="{MAIN}">"#);
        if !self.numbers.is_empty() {
            write!(xml, r#"<numFmts count="{}">"#, self.numbers.len()).unwrap();
            for ((kind, decimals), id) in ordered(&self.numbers) {
                let decimal = if decimals == 0 {
                    String::new()
                } else {
                    format!(".{}", "0".repeat(usize::from(decimals)))
                };
                let code = match kind {
                    "number" => format!("0{decimal}"),
                    "percent" => format!("0{decimal}%"),
                    "currency" => format!("&quot;$&quot;#,##0{decimal}"),
                    _ => unreachable!("validated numeric format"),
                };
                write!(xml, r#"<numFmt numFmtId="{id}" formatCode="{code}"/>"#).unwrap();
            }
            xml.push_str("</numFmts>");
        }
        write!(
            xml,
            r#"<fonts count="{}"><font><sz val="11"/><name val="Calibri"/></font>"#,
            self.fonts.len() + 1
        )
        .unwrap();
        for ((marks, color), _) in ordered(&self.fonts) {
            xml.push_str("<font>");
            for (bit, element) in ["b", "i", "u", "strike"].into_iter().enumerate() {
                if marks & (1 << bit) != 0 {
                    write!(xml, "<{element}/>").unwrap();
                }
            }
            xml.push_str(r#"<sz val="11"/>"#);
            if let Some(color) = color {
                write!(xml, r#"<color rgb="FF{}"/>"#, &color[1..]).unwrap();
            }
            xml.push_str(r#"<name val="Calibri"/></font>"#);
        }
        write!(xml, r#"</fonts><fills count="{}"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>"#, self.fills.len() + DEFAULT_FILL_COUNT).unwrap();
        for (color, _) in ordered(&self.fills) {
            write!(xml, r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{}"/><bgColor indexed="64"/></patternFill></fill>"#, &color[1..]).unwrap();
        }
        xml.push_str(r#"</fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#);
        write!(
            xml,
            r#"<cellXfs count="{}"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>"#,
            self.formats.len() + 1
        )
        .unwrap();
        for ((font, fill, number, align), _) in ordered(&self.formats) {
            write!(
                xml,
                r#"<xf numFmtId="{number}" fontId="{font}" fillId="{fill}" borderId="0" xfId="0""#
            )
            .unwrap();
            for (id, attribute) in [(font, "Font"), (fill, "Fill"), (number, "NumberFormat")] {
                if id != 0 {
                    write!(xml, " apply{attribute}=\"1\"").unwrap();
                }
            }
            if let Some(align) = align {
                write!(
                    xml,
                    r#" applyAlignment="1"><alignment horizontal="{align}"/></xf>"#
                )
                .unwrap();
            } else {
                xml.push_str("/>");
            }
        }
        xml.push_str(r#"</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>"#);
        super::super::conditional::write_styles(&mut xml, &self.differential);
        xml.push_str("</styleSheet>");
        Some(xml)
    }
}

fn ordered<K: Copy>(entries: &BTreeMap<K, usize>) -> Vec<(K, usize)> {
    let mut entries: Vec<_> = entries.iter().map(|(&key, &id)| (key, id)).collect();
    entries.sort_unstable_by_key(|&(_, id)| id);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_fill_limit_leaves_room_for_both_standard_records() {
        let fills: Vec<_> = (0..=MAX_CUSTOM_FILLS)
            .map(|index| CellStyle {
                fill: Some(format!("#{index:06X}")),
                ..CellStyle::default()
            })
            .collect();
        let mut table = Styles::default();
        for style in &fills[..MAX_CUSTOM_FILLS] {
            table.index(style).unwrap();
        }
        assert_eq!(table.index(&fills[0]).unwrap(), 1);
        assert_eq!(
            table.index(&fills[MAX_CUSTOM_FILLS]).unwrap_err(),
            "XLSX supports at most 4094 distinct custom fills"
        );
        assert!(table.xml().unwrap().contains(r#"<fills count="4096">"#));
    }
}
