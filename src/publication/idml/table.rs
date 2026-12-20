use std::{collections::BTreeSet, fmt::Write};

use roxmltree::Node;

use crate::publication::story::tables::{
    Cell, CellRange, GridStyle, MAX_CELL_CHARS, MAX_CELLS, MAX_COLUMNS, MAX_ROWS, Row, Table,
};
use crate::typography::StoryAlign;

use super::{
    PT_PER_MM, Style, esc,
    import::{Palette, close, flag, number},
};

pub(super) fn paragraph_table<'tree, 'xml>(
    paragraph: Node<'tree, 'xml>,
) -> Result<Option<Node<'tree, 'xml>>, String> {
    let mut tables = paragraph
        .children()
        .filter(|node| node.has_tag_name("CharacterStyleRange"))
        .flat_map(|range| range.children().filter(|node| node.has_tag_name("Table")));
    let Some(table) = tables.next() else {
        return Ok(None);
    };
    let valid = tables.next().is_none()
        && paragraph.children().filter(Node::is_element).all(|range| {
            range.has_tag_name("Properties")
                || range.has_tag_name("CharacterStyleRange")
                    && range.children().all(|node| {
                        node == table
                            || node.has_tag_name("Br")
                            || node.has_tag_name("Properties")
                            || node.is_text()
                                && node.text().is_none_or(|text| text.trim().is_empty())
                    })
        });
    let breaks = paragraph
        .children()
        .flat_map(|range| range.children())
        .filter(|node| node.has_tag_name("Br"))
        .count();
    if !valid || breaks > 1 {
        return Err("an IDML table must occupy its own paragraph".into());
    }
    Ok(Some(table))
}

fn quantity(node: Node<'_, '_>, key: &str, default: usize, max: usize) -> Result<usize, String> {
    let value = match node.attribute(key) {
        None => Some(default),
        Some(value) => value.parse().ok(),
    };
    value
        .filter(|&value| value <= max)
        .ok_or_else(|| format!("invalid IDML table {key}"))
}

fn default_value(node: Node<'_, '_>, key: &str, candidates: &[&str]) -> Result<(), String> {
    if node
        .attribute(key)
        .is_some_and(|value| !candidates.contains(&value))
    {
        return Err(format!("unsupported IDML table {key}"));
    }
    Ok(())
}

fn expect_number(node: Node<'_, '_>, key: &str, expected: f64) -> Result<(), String> {
    if !close(number(node, key, expected)?, expected) {
        return Err(format!("unsupported IDML table {key}"));
    }
    Ok(())
}

fn rgb(palette: &Palette, reference: &str) -> Result<String, String> {
    let mut warnings = BTreeSet::new();
    let paint = palette.paint(reference, &mut warnings);
    if !warnings.is_empty() {
        return Err("IDML table colors must use resolved RGB swatches".into());
    }
    Ok(paint)
}

fn border(
    node: Node<'_, '_>,
    ends: &str,
    default: &(String, f64),
    palette: &Palette,
) -> Result<(String, f64), String> {
    let weight = number(node, &format!("{ends}StrokeWeight"), default.1)?;
    let color = node
        .attribute(format!("{ends}StrokeColor").as_str())
        .map(|reference| rgb(palette, reference))
        .transpose()?
        .unwrap_or_else(|| default.0.clone());
    expect_number(node, &format!("{ends}StrokeTint"), 100.0)?;
    default_value(
        node,
        &format!("{ends}StrokeType"),
        &["StrokeStyle/$ID/Solid", "StrokeStyle/Solid"],
    )?;
    default_value(
        node,
        &format!("{ends}StrokeGapColor"),
        &["Swatch/None", "n"],
    )?;
    Ok((color, weight))
}

fn cell_text(node: Node<'_, '_>, style: &Style, palette: &Palette) -> Result<Cell, String> {
    let mut text = String::new();
    let mut alignment = None;
    let mut color = None;
    let mut paragraphs = node.children().filter(Node::is_element).peekable();
    while let Some(paragraph) = paragraphs.next() {
        if !paragraph.has_tag_name("ParagraphStyleRange") {
            return Err("IDML table cells only support plain paragraphs".into());
        }
        default_value(paragraph, "AppliedParagraphStyle", &[&style.id])?;
        if paragraph
            .attributes()
            .any(|attr| !matches!(attr.name(), "AppliedParagraphStyle" | "Justification"))
        {
            return Err("unsupported IDML table cell paragraph formatting".into());
        }
        let align =
            match paragraph
                .attribute("Justification")
                .unwrap_or(match style.align.as_str() {
                    "center" => "CenterAlign",
                    "right" => "RightAlign",
                    _ => "LeftAlign",
                }) {
                "LeftAlign" => StoryAlign::Left,
                "CenterAlign" => StoryAlign::Center,
                "RightAlign" => StoryAlign::Right,
                _ => return Err("unsupported IDML table cell alignment".into()),
            };
        if alignment.replace(align).is_some_and(|prior| prior != align) {
            return Err("mixed IDML table cell alignments are unsupported".into());
        }
        for range in paragraph.children().filter(Node::is_element) {
            if !range.has_tag_name("CharacterStyleRange")
                || range
                    .attributes()
                    .any(|attr| !matches!(attr.name(), "AppliedCharacterStyle" | "FillColor"))
            {
                return Err("unsupported IDML table cell character formatting".into());
            }
            default_value(
                range,
                "AppliedCharacterStyle",
                &[
                    "CharacterStyle/$ID/[No character style]",
                    "CharacterStyle/$ID/[None]",
                ],
            )?;
            let ink = range
                .attribute("FillColor")
                .map(|reference| rgb(palette, reference))
                .transpose()?
                .unwrap_or_else(|| style.fill.clone());
            if ink == "none" || color.replace(ink.clone()).is_some_and(|prior| prior != ink) {
                return Err("unsupported mixed or transparent IDML table cell text color".into());
            }
            for part in range
                .children()
                .filter(|child| child.is_element() || child.is_pi())
            {
                match part.tag_name().name() {
                    "Content" if part.children().all(|item| item.is_text()) => {
                        for value in part.children().filter_map(|item| item.text()) {
                            text.push_str(value);
                        }
                    }
                    "Br" if part.first_child().is_none() => text.push('\n'),
                    _ => return Err(
                        "IDML table cells cannot contain graphics, special text, or nested tables"
                            .into(),
                    ),
                }
            }
        }
        if paragraphs.peek().is_some() && !text.ends_with('\n') {
            return Err("IDML table cell paragraphs require explicit line breaks".into());
        }
    }
    if text.chars().count() > MAX_CELL_CHARS {
        return Err("IDML table cell text is too long".into());
    }
    Ok(Cell {
        text,
        fill: None,
        text_color: color.or_else(|| Some(style.fill.clone())),
        align: alignment,
    })
}

pub(super) fn read(
    node: Node<'_, '_>,
    anchor: usize,
    style: &Style,
    palette: &Palette,
) -> Result<Table, String> {
    let headers = quantity(node, "HeaderRowCount", 0, MAX_ROWS)?;
    let body = quantity(node, "BodyRowCount", 0, MAX_ROWS)?;
    let row_count = headers + body;
    let columns = quantity(node, "ColumnCount", 0, MAX_COLUMNS)?;
    if body == 0 || columns == 0 || row_count > MAX_ROWS || row_count * columns > MAX_CELLS {
        return Err("IDML table dimensions exceed editable table limits".into());
    }
    default_value(node, "TableDirection", &["LeftToRightDirection"])?;
    default_value(
        node,
        "AppliedTableStyle",
        &[
            "TableStyle/$ID/[Basic Table]",
            "TableStyle/$ID/[No Table Style]",
        ],
    )?;
    default_value(
        node,
        "HeaderBehavior",
        &["RepeatOnEachTextColumn", "RepeatOnce"],
    )?;
    for key in [
        "FooterRowCount",
        "StartRowFillCount",
        "EndRowFillCount",
        "StartColumnFillCount",
        "EndColumnFillCount",
        "StartRowStrokeCount",
        "EndRowStrokeCount",
        "StartColumnStrokeCount",
        "EndColumnStrokeCount",
        "SpaceBefore",
        "SpaceAfter",
    ] {
        expect_number(node, key, 0.0)?;
    }
    for attribute in node.attributes() {
        let key = attribute.name();
        let basic = matches!(
            key,
            "Self"
                | "Name"
                | "HeaderRowCount"
                | "FooterRowCount"
                | "BodyRowCount"
                | "ColumnCount"
                | "AppliedTableStyle"
                | "TableDirection"
                | "SpaceBefore"
                | "SpaceAfter"
                | "HeaderBehavior"
                | "FooterBehavior"
        );
        let border = ["Top", "Bottom", "Left", "Right"].into_iter().any(|side| {
            key.strip_prefix(&format!("{side}BorderStroke"))
                .is_some_and(|kind| {
                    matches!(kind, "Weight" | "Type" | "Tint" | "Color" | "GapColor")
                })
        });
        // With a zero start/end count these controls do not appear in the table.
        let inactive_band = ["StartRow", "EndRow", "StartColumn", "EndColumn"]
            .into_iter()
            .any(|prefix| {
                key.strip_prefix(prefix).is_some_and(|name| {
                    name.starts_with("Fill") || name.starts_with("Stroke") || name == "LineStyle"
                })
            })
            || key.starts_with("SkipFirstAlternatingStroke")
            || key.starts_with("SkipLastAlternatingStroke");
        if !basic && !border && !inactive_band {
            return Err(format!("unsupported IDML table attribute {key}"));
        }
    }
    let grid_border = border(node, "TopBorder", &("#000000".into(), 1.0), palette)?;
    for side in ["LeftBorder", "BottomBorder", "RightBorder"] {
        if border(node, side, &grid_border, palette)? != grid_border {
            return Err("nonuniform IDML table borders are unsupported".into());
        }
    }
    let mut rows = vec![None; row_count];
    let mut widths = vec![None; columns];
    let mut cells = Vec::new();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Row" => {
                let index = quantity(child, "Name", row_count, row_count)?;
                let height = number(child, "SingleRowHeight", 3.0)?;
                let exact = !flag(child, "AutoGrow", true)?;
                if !exact && !close(height, number(child, "MinimumHeight", height)?) {
                    return Err("unsupported IDML table row minimum height".into());
                }
                if index >= row_count
                    || rows[index]
                        .replace(Row {
                            height_mm: height / PT_PER_MM,
                            exact,
                            cells: vec![Cell::default(); columns],
                        })
                        .is_some()
                {
                    return Err("invalid or duplicate IDML table row".into());
                }
            }
            "Column" => {
                let index = quantity(child, "Name", columns, columns)?;
                if index >= columns
                    || widths[index]
                        .replace(number(child, "SingleColumnWidth", 0.0)? / PT_PER_MM)
                        .is_some()
                {
                    return Err("invalid or duplicate IDML table column".into());
                }
            }
            "Cell" if cells.len() < row_count * columns => cells.push(child),
            _ => return Err("unsupported or excess IDML table content".into()),
        }
    }
    let mut rows = rows
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("missing IDML table rows")?;
    let column_widths_mm = widths
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("missing IDML table columns")?;
    let mut occupied = vec![false; row_count * columns];
    let mut padding = None;
    let mut merges = Vec::new();
    for cell in cells {
        let (column, row) = cell
            .attribute("Name")
            .and_then(|name| name.split_once(':'))
            .and_then(|(col, row)| Some((col.parse::<usize>().ok()?, row.parse::<usize>().ok()?)))
            .ok_or("invalid IDML table cell address")?;
        let end_row = row
            .checked_add(quantity(cell, "RowSpan", 1, MAX_ROWS)?)
            .ok_or("invalid IDML row span")?;
        let end_col = column
            .checked_add(quantity(cell, "ColumnSpan", 1, MAX_COLUMNS)?)
            .ok_or("invalid IDML column span")?;
        if end_row > row_count
            || end_col > columns
            || end_row <= row
            || end_col <= column
            || row < headers && end_row > headers
        {
            return Err("invalid IDML table cell span".into());
        }
        for r in row..end_row {
            for c in column..end_col {
                if std::mem::replace(&mut occupied[r * columns + c], true) {
                    return Err("overlapping IDML table cells".into());
                }
            }
        }
        if end_row > row + 1 || end_col > column + 1 {
            merges.push(CellRange {
                from: [row + 1, column + 1],
                to: [end_row, end_col],
            });
        }
        for (key, candidates) in [
            ("AppliedCellStyle", &["CellStyle/$ID/[None]"][..]),
            ("VerticalJustification", &["TopAlign"][..]),
            ("FirstBaselineOffset", &["AscentOffset"][..]),
            ("DiagonalLineInFront", &["true"][..]),
        ] {
            default_value(cell, key, candidates)?;
        }
        for key in [
            "RotationAngle",
            "MinimumFirstBaselineOffset",
            "TopLeftDiagonalLine",
            "TopRightDiagonalLine",
        ] {
            if cell.attribute(key).is_some_and(|value| value == "false") {
                continue;
            }
            expect_number(cell, key, 0.0)?;
        }
        if cell.attributes().any(|attr| {
            attr.name().contains("Diagonal")
                && attr.value() != "false"
                && attr.name() != "DiagonalLineInFront"
        }) {
            return Err("diagonal IDML table cell strokes are unsupported".into());
        }
        let inset = number(cell, "TopInset", 4.0)?;
        if padding
            .replace(inset)
            .is_some_and(|value| !close(value, inset))
        {
            return Err("nonuniform IDML table cell padding is unsupported".into());
        }
        for side in ["Top", "Left", "Bottom", "Right"] {
            expect_number(cell, &format!("{side}Inset"), inset)?;
            expect_number(cell, &format!("Text{side}Inset"), inset)?;
            if border(
                cell,
                &format!("{side}Edge"),
                &("#000000".into(), 1.0),
                palette,
            )? != grid_border
            {
                return Err("nonuniform IDML table cell borders are unsupported".into());
            }
        }
        for attribute in cell.attributes() {
            let key = attribute.name();
            let standard = matches!(
                key,
                "Self"
                    | "Name"
                    | "ColumnSpan"
                    | "RowSpan"
                    | "AppliedCellStyle"
                    | "FillColor"
                    | "FillTint"
                    | "VerticalJustification"
                    | "FirstBaselineOffset"
                    | "MinimumFirstBaselineOffset"
                    | "RotationAngle"
                    | "DiagonalLineInFront"
                    | "TopLeftDiagonalLine"
                    | "TopRightDiagonalLine"
            );
            let edge = ["Top", "Bottom", "Left", "Right"].into_iter().any(|side| {
                key == format!("{side}Inset")
                    || key == format!("Text{side}Inset")
                    || key
                        .strip_prefix(&format!("{side}EdgeStroke"))
                        .is_some_and(|kind| {
                            matches!(
                                kind,
                                "Weight" | "Color" | "Tint" | "Type" | "Priority" | "GapColor"
                            )
                        })
            });
            if !standard && !edge {
                return Err(format!("unsupported IDML table cell attribute {key}"));
            }
        }
        expect_number(cell, "FillTint", 100.0)?;
        let mut value = cell_text(cell, style, palette)?;
        value.fill = Some(rgb(
            palette,
            cell.attribute("FillColor").unwrap_or("Swatch/None"),
        )?);
        rows[row].cells[column] = value;
    }
    if occupied.contains(&false) {
        return Err("IDML table cells do not cover the complete grid".into());
    }
    merges.sort_by_key(|range| range.from);
    Ok(Table {
        id: String::new(),
        story: String::new(),
        name: node
            .attribute("Name")
            .filter(|name| crate::presentation::validate_name(name).is_ok())
            .unwrap_or("IDML table")
            .to_owned(),
        anchor,
        header_rows: headers,
        repeat_header: node.attribute("HeaderBehavior") != Some("RepeatOnce"),
        column_widths_mm,
        rows,
        merges,
        style: GridStyle {
            header_fill: "none".into(),
            header_text: style.fill.clone(),
            body_fill: "none".into(),
            alternate_fill: "none".into(),
            border: grid_border.0,
            border_mm: grid_border.1 / PT_PER_MM,
            padding_mm: padding.unwrap_or(4.0) / PT_PER_MM,
        },
    })
}

pub(super) fn validate_export(table: &Table) -> Result<(), String> {
    for merge in &table.merges {
        for row in merge.from[0]..=merge.to[0] {
            for column in merge.from[1]..=merge.to[1] {
                if [row, column] == merge.from {
                    continue;
                }
                let cell = &table.rows[row - 1].cells[column - 1];
                if !cell.text.is_empty()
                    || cell.fill.is_some()
                    || cell.text_color.is_some()
                    || cell.align.is_some()
                {
                    return Err(
                        "split table cells containing hidden text or formatting before IDML export"
                            .into(),
                    );
                }
            }
        }
    }
    Ok(())
}

pub(super) fn write<'a>(
    xml: &mut String,
    table: &Table,
    id: &str,
    style_id: &str,
    style: &Style,
    paint: impl Fn(&str) -> &'a str,
) {
    let character = "CharacterStyle/$ID/[No character style]";
    let header = if table.repeat_header {
        "RepeatOnEachTextColumn"
    } else {
        "RepeatOnce"
    };
    write!(xml, "<ParagraphStyleRange AppliedParagraphStyle=\"{style_id}\"><CharacterStyleRange AppliedCharacterStyle=\"{character}\"><Table Self=\"{id}\" Name=\"{}\" HeaderRowCount=\"{}\" FooterRowCount=\"0\" BodyRowCount=\"{}\" ColumnCount=\"{}\" HeaderBehavior=\"{header}\" SpaceBefore=\"0\" SpaceAfter=\"0\" AppliedTableStyle=\"TableStyle/$ID/[Basic Table]\" TableDirection=\"LeftToRightDirection\"",
        esc(&table.name), table.header_rows, table.rows.len() - table.header_rows, table.column_widths_mm.len()).unwrap();
    let stroke = paint(&table.style.border);
    let weight = table.style.border_mm * PT_PER_MM;
    for side in ["TopBorder", "LeftBorder", "BottomBorder", "RightBorder"] {
        write!(xml, " {side}StrokeColor=\"{stroke}\" {side}StrokeWeight=\"{weight:.8}\" {side}StrokeTint=\"100\" {side}StrokeType=\"StrokeStyle/$ID/Solid\"").unwrap();
    }
    xml.push('>');
    for (index, row) in table.rows.iter().enumerate() {
        let height = row.height_mm * PT_PER_MM;
        write!(xml, "<Row Self=\"{id}r{index}\" Name=\"{index}\" SingleRowHeight=\"{height:.8}\" MinimumHeight=\"{height:.8}\" AutoGrow=\"{}\"/>",!row.exact).unwrap();
    }
    for (index, width) in table.column_widths_mm.iter().enumerate() {
        write!(
            xml,
            "<Column Self=\"{id}c{index}\" Name=\"{index}\" SingleColumnWidth=\"{:.8}\"/>",
            width * PT_PER_MM
        )
        .unwrap();
    }
    let padding = table.style.padding_mm * PT_PER_MM;
    for (row_index, row) in table.rows.iter().enumerate() {
        let is_header = row_index < table.header_rows;
        let background = if is_header {
            &table.style.header_fill
        } else if (row_index - table.header_rows).is_multiple_of(2) {
            &table.style.body_fill
        } else {
            &table.style.alternate_fill
        };
        for (column, cell) in row.cells.iter().enumerate() {
            let range = table.range_at(row_index + 1, column + 1);
            if range.from != [row_index + 1, column + 1] {
                continue;
            }
            write!(xml,"<Cell Self=\"{id}i{row_index}c{column}\" Name=\"{column}:{row_index}\" RowSpan=\"{}\" ColumnSpan=\"{}\" AppliedCellStyle=\"CellStyle/$ID/[None]\" FillColor=\"{}\" FillTint=\"100\" VerticalJustification=\"TopAlign\" FirstBaselineOffset=\"AscentOffset\"",
                range.to[0] - row_index, range.to[1] - column, paint(cell.fill.as_deref().unwrap_or(background))).unwrap();
            for side in ["Top", "Left", "Bottom", "Right"] {
                write!(xml," {side}Inset=\"{padding:.8}\" Text{side}Inset=\"{padding:.8}\" {side}EdgeStrokeColor=\"{stroke}\" {side}EdgeStrokeWeight=\"{weight:.8}\" {side}EdgeStrokeTint=\"100\" {side}EdgeStrokeType=\"StrokeStyle/$ID/Solid\"").unwrap();
            }
            let align = match cell.align {
                Some(StoryAlign::Left) => "LeftAlign",
                Some(StoryAlign::Center) => "CenterAlign",
                Some(StoryAlign::Right) => "RightAlign",
                None => match style.align.as_str() {
                    "center" => "CenterAlign",
                    "right" => "RightAlign",
                    _ => "LeftAlign",
                },
            };
            let color = paint(cell.text_color.as_deref().unwrap_or(if is_header {
                &table.style.header_text
            } else {
                &style.fill
            }));
            write!(xml,"><ParagraphStyleRange AppliedParagraphStyle=\"{style_id}\" Justification=\"{align}\"><CharacterStyleRange AppliedCharacterStyle=\"{character}\" FillColor=\"{color}\">").unwrap();
            for (index, line) in cell.text.split('\n').enumerate() {
                if index > 0 {
                    xml.push_str("<Br/>");
                }
                write!(xml, "<Content>{}</Content>", esc(line)).unwrap();
            }
            xml.push_str("</CharacterStyleRange></ParagraphStyleRange></Cell>");
        }
    }
    xml.push_str("</Table><Br/></CharacterStyleRange></ParagraphStyleRange>\n");
}
