use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use super::{Address, Document, GRID_MAX_COLUMNS, Range, Scalar, Sheet, evaluate, valid_layer_id};
use crate::present;

pub const GRID_MAX_TABLES: usize = 32;
pub const GRID_MAX_TABLE_NAME_BYTES: usize = 255;
pub const GRID_MAX_TABLE_HEADER_BYTES: usize = 255;
pub const GRID_TABLE_STYLES: &[&str] = &[
    "TableStyleMedium2",
    "TableStyleMedium4",
    "TableStyleMedium9",
    "TableStyleLight9",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::grid) struct Table {
    pub(in crate::docs::grid) id: String,
    pub(in crate::docs::grid) range: String,
    pub(in crate::docs::grid) name: String,
    pub(in crate::docs::grid) style: String,
    pub(in crate::docs::grid) banded_rows: bool,
    pub(in crate::docs::grid) banded_columns: bool,
    pub(in crate::docs::grid) first_column: bool,
    pub(in crate::docs::grid) last_column: bool,
    #[serde(deserialize_with = "deserialize_columns")]
    pub(in crate::docs::grid) columns: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TableEdit {
    sheet: String,
    id: String,
    #[serde(default, deserialize_with = "present")]
    range: Option<String>,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    style: Option<String>,
    #[serde(default, deserialize_with = "present")]
    banded_rows: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    banded_columns: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    first_column: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    last_column: Option<bool>,
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Table>, D::Error> {
    bounded_list::<D, Table, GRID_MAX_TABLES>(deserializer)
}

fn deserialize_columns<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, { GRID_MAX_COLUMNS as usize }>(deserializer)
}

fn bounded_list<'de, D: Deserializer<'de>, T: Deserialize<'de>, const MAX: usize>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    struct List<T, const MAX: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const MAX: usize> de::Visitor<'de> for List<T, MAX> {
        type Value = Vec<T>;
        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(out, "a table list with at most {MAX} entries")
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut items = Vec::new();
            while items.len() < MAX {
                match seq.next_element()? {
                    Some(item) => items.push(item),
                    None => return Ok(items),
                }
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(format!(
                    "table list exceeds {MAX} entries"
                )));
            }
            Ok(items)
        }
    }
    deserializer.deserialize_seq(List::<T, MAX>(std::marker::PhantomData))
}

fn header_range(range: Range) -> impl Iterator<Item = Address> {
    (range.start.col()..=range.end.col()).map(move |col| Address::new(range.start.row(), col))
}

fn overlaps(a: Range, b: Range) -> bool {
    a.start.row() <= b.end.row()
        && b.start.row() <= a.end.row()
        && a.start.col() <= b.end.col()
        && b.start.col() <= a.end.col()
}

fn table_range(value: &str) -> Result<Range, String> {
    let range = Range::parse(value)?;
    if range.start.row() == range.end.row() {
        return Err("a table needs a header row and at least one data row".into());
    }
    Ok(range)
}

fn cell_reference(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if matches!(upper.as_str(), "R" | "C") {
        return true;
    }
    if let Some((row, col)) = upper
        .strip_prefix('R')
        .and_then(|value| value.split_once('C'))
        && row.bytes().all(|b| b.is_ascii_digit())
        && col.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    let count = upper.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(1..=3).contains(&count) {
        return false;
    }
    let (col, row) = upper.split_at(count);
    let col = col
        .bytes()
        .fold(0u32, |acc, b| acc * 26 + u32::from(b - b'A' + 1));
    col <= 16384
        && row.bytes().all(|b| b.is_ascii_digit())
        && row
            .parse::<u32>()
            .is_ok_and(|row| (1..=1_048_576).contains(&row))
}

pub(in crate::docs::grid) fn check_info(id: &str, name: &str, style: &str) -> Result<(), String> {
    if id.len() > GRID_MAX_TABLE_NAME_BYTES || !valid_layer_id(id) {
        return Err(format!("invalid table ID {id:?}"));
    }
    if name.len() > GRID_MAX_TABLE_NAME_BYTES
        || !valid_layer_id(name)
        || name.contains('-')
        || cell_reference(name)
    {
        return Err(format!(
            "invalid table name {name:?}; use a workbook identifier other than a cell reference"
        ));
    }
    if !GRID_TABLE_STYLES.contains(&style) {
        return Err(format!("unsupported table style {style:?}"));
    }
    Ok(())
}

pub(in crate::docs::grid) fn check_header(header: &str) -> Result<(), String> {
    if header.trim().is_empty()
        || header.len() > GRID_MAX_TABLE_HEADER_BYTES
        || header
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
    {
        return Err(format!(
            "table headers must contain text and fit within {GRID_MAX_TABLE_HEADER_BYTES} UTF-8 bytes"
        ));
    }
    Ok(())
}

pub(super) fn validate(sheets: &[Sheet]) -> Result<(), String> {
    if sheets.iter().map(|sheet| sheet.tables.len()).sum::<usize>() > GRID_MAX_TABLES {
        return Err("document exceeds the table limit".into());
    }
    let mut names = HashSet::new();
    for sheet in sheets {
        let mut ids = HashSet::new();
        let mut ranges = Vec::new();
        for table in &sheet.tables {
            check_info(&table.id, &table.name, &table.style)?;
            if !names.insert(table.name.to_ascii_lowercase()) {
                return Err("duplicate workbook table name".into());
            }
            if !ids.insert(&table.id) {
                return Err("duplicate sheet table ID".into());
            }
            let range = table_range(&table.range)?;
            if ranges.iter().any(|&other| overlaps(range, other)) {
                return Err("tables on a sheet cannot overlap".into());
            }
            ranges.push(range);
            if range.canonical() != table.range || table.columns.len() != range.cols() {
                return Err("stored table range and columns are inconsistent".into());
            }
            let mut seen = HashSet::new();
            for (address, header) in header_range(range).zip(&table.columns) {
                check_header(header)?;
                if !seen.insert(header.to_lowercase()) {
                    return Err("duplicate stored table column name".into());
                }
                if !sheet.cells.get(&address).is_some_and(|input| {
                    !input.starts_with('=') && matches!(evaluate::literal(input),Scalar::Text(value) if value.as_ref() == header)
                }) {
                    return Err(format!("stored table header at {address} does not match its literal cell"));
                }
            }
        }
    }
    Ok(())
}

fn header_input(header: &str) -> String {
    if header.starts_with(['=', '\'']) || evaluate::inferred_scalar(header).is_some() {
        format!("'{header}")
    } else {
        header.to_owned()
    }
}

fn normalize(
    sheet: &Sheet,
    range: Range,
    preserved: impl Fn(Address) -> bool,
    resize: bool,
) -> Result<Vec<(Address, String)>, String> {
    let mut columns = Vec::with_capacity(range.cols());
    let mut used = HashSet::new();
    for address in header_range(range) {
        let input = sheet.cells.get(&address).map_or("", String::as_str);
        if input.starts_with('=') {
            return Err(format!("table header {address} cannot contain a formula"));
        }
        let title = match evaluate::literal(input) {
            Scalar::Number(value) => value.to_string(),
            Scalar::Bool(true) => "TRUE".to_owned(),
            Scalar::Bool(false) => "FALSE".to_owned(),
            Scalar::Text(value) => value.to_string(),
            _ => String::new(),
        };
        let keep = preserved(address);
        if keep {
            used.insert(title.to_lowercase());
        }
        columns.push((address, title, keep));
    }
    for (index, (_, title, keep)) in columns.iter_mut().enumerate() {
        if *keep {
            continue;
        }
        if title.trim().is_empty() {
            if resize {
                continue;
            }
            *title = format!("Column{}", index + 1);
        }
        if !used.insert(title.to_lowercase()) {
            for suffix in 2.. {
                let candidate = format!("{title}{suffix}");
                if used.insert(candidate.to_lowercase()) {
                    *title = candidate;
                    break;
                }
            }
        }
    }
    let mut next_blank = 1;
    for (_, title, keep) in &mut columns {
        if !*keep && title.trim().is_empty() {
            for suffix in next_blank.. {
                let candidate = format!("Column{suffix}");
                if used.insert(candidate.to_lowercase()) {
                    *title = candidate;
                    next_blank = suffix + 1;
                    break;
                }
            }
        }
        check_header(title)?;
    }
    Ok(columns
        .into_iter()
        .map(|(addr, title, _)| (addr, title))
        .collect())
}

impl Sheet {
    pub(super) fn require_clear_table_headers(&self, destination: Range) -> Result<(), String> {
        for table in &self.tables {
            let range = table_range(&table.range)?;
            let header = Range::new(
                range.start,
                Address::new(range.start.row(), range.end.col()),
            );
            if overlaps(destination, header) {
                return Err(format!(
                    "Split destination overlaps the header of table {:?}",
                    table.id
                ));
            }
        }
        Ok(())
    }

    pub(super) fn sync_table_headers(&mut self, changed: Range) -> Result<(), String> {
        for index in 0..self.tables.len() {
            let range = table_range(&self.tables[index].range)?;
            let head = Range::new(
                range.start,
                Address::new(range.start.row(), range.end.col()),
            );
            if !overlaps(changed, head) {
                continue;
            }
            let columns = normalize(self, range, |address| !changed.contains(address), false)?;
            self.tables[index].columns = self.write_table_headers(columns);
        }
        Ok(())
    }

    fn write_table_headers(&mut self, columns: Vec<(Address, String)>) -> Vec<String> {
        columns
            .into_iter()
            .map(|(address, title)| {
                self.cells.insert(address, header_input(&title));
                title
            })
            .collect()
    }
}

impl Document {
    pub(crate) fn edit_table(
        &mut self,
        edit: TableEdit,
        add: bool,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        let sheet = &docs.sheets[index];
        let existing = sheet.tables.iter().position(|table| table.id == edit.id);
        let mut table = if add {
            if existing.is_some() {
                return Err("duplicate sheet table ID".into());
            }
            if docs.sheets.iter().map(|s| s.tables.len()).sum::<usize>() >= GRID_MAX_TABLES {
                return Err("document exceeds the table limit".into());
            }
            let occupied = |name: &str| {
                docs.sheets
                    .iter()
                    .flat_map(|s| &s.tables)
                    .any(|t| t.name.eq_ignore_ascii_case(name))
            };
            let default_name = || {
                (1..)
                    .map(|i| format!("Table{i}"))
                    .find(|name| !occupied(name))
                    .expect("bounded table names")
            };
            Table {
                id: edit.id,
                name: edit.name.clone().unwrap_or_else(default_name),
                range: String::new(),
                style: GRID_TABLE_STYLES[0].into(),
                banded_rows: true,
                banded_columns: false,
                first_column: false,
                last_column: false,
                columns: Vec::new(),
            }
        } else {
            if edit.range.is_none()
                && edit.name.is_none()
                && edit.style.is_none()
                && edit.banded_rows.is_none()
                && edit.banded_columns.is_none()
                && edit.first_column.is_none()
                && edit.last_column.is_none()
            {
                return Err("set_table requires at least one option".into());
            }
            sheet.tables[existing.ok_or("unknown sheet table ID")?].clone()
        };
        if let Some(name) = edit.name {
            table.name = name;
        }
        if let Some(style) = edit.style {
            table.style = style;
        }
        if let Some(value) = edit.banded_rows {
            table.banded_rows = value;
        }
        if let Some(value) = edit.banded_columns {
            table.banded_columns = value;
        }
        if let Some(value) = edit.first_column {
            table.first_column = value;
        }
        if let Some(value) = edit.last_column {
            table.last_column = value;
        }
        check_info(&table.id, &table.name, &table.style)?;
        for (sheet_index, sheet) in docs.sheets.iter().enumerate() {
            for (table_index, other) in sheet.tables.iter().enumerate() {
                if sheet_index == index && Some(table_index) == existing {
                    continue;
                }
                if table.name.eq_ignore_ascii_case(&other.name) {
                    return Err("duplicate workbook table name".into());
                }
            }
        }
        if add && edit.range.is_none() {
            return Err("add_table requires a range".into());
        }
        if let Some(target) = edit.range {
            let range = table_range(&target)?;
            sheet.require_unreserved_pivot_range(range)?;
            let original = existing
                .map(|i| table_range(&sheet.tables[i].range))
                .transpose()?;
            if let Some(original) = original
                && (original.start.row() != range.start.row() || !overlaps(original, range))
            {
                return Err(
                    "resized table must retain the header row and overlap the old range".into(),
                );
            }
            for (i, other) in sheet.tables.iter().enumerate() {
                if Some(i) != existing && overlaps(range, table_range(&other.range)?) {
                    return Err("tables on a sheet cannot overlap".into());
                }
            }
            let could_cover_spill = header_range(range).any(|address| {
                !original.is_some_and(|old| old.contains(address))
                    && !sheet.cells.contains_key(&address)
            }) && sheet.cells.values().any(|input| input.starts_with('='));
            if could_cover_spill {
                docs.calculate_grid_intermediate(recalculations, "table headers")?;
                for address in header_range(range) {
                    if docs.calculated_grid()?[index]
                        .get(&address)
                        .is_some_and(|cell| cell.spill_from.is_some() || cell.spill_range.is_some())
                    {
                        return Err(format!(
                            "table header {address} cannot contain a spilled formula result"
                        ));
                    }
                }
            }
            let sheet = &mut docs.sheets[index];
            let columns = normalize(
                sheet,
                range,
                |address| original.is_some_and(|old| old.contains(address)),
                original.is_some(),
            )?;
            table.columns = sheet.write_table_headers(columns);
            table.range = range.canonical();
            docs.grid_dirty = true;
        }
        let tables = &mut docs.sheets[index].tables;
        if let Some(i) = existing {
            tables[i] = table;
        } else {
            tables.push(table);
        }
        Ok(())
    }

    pub(crate) fn remove_table(&mut self, sheet: &str, id: &str) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let tables = &mut docs.sheets[index].tables;
        let position = tables
            .iter()
            .position(|table| table.id == id)
            .ok_or("unknown sheet table ID")?;
        tables.remove(position);
        Ok(())
    }

    /// Reads an editable table and its calculated data rows, excluding its headers.
    pub fn sheet_table(&self, sheet: &str, id: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(sheet)?;
        let table = docs.sheets[index]
            .tables
            .iter()
            .find(|table| table.id == id)
            .ok_or("unknown sheet table ID")?;
        let range = table_range(&table.range)?;
        let data = Range::new(
            Address::new(range.start.row() + 1, range.start.col()),
            range.end,
        );
        let mut read = self.sheet_range(sheet, &data.canonical())?;
        Ok(json!({"sheet":sheet,"table":table,"rows":read["rows"].take()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Delimiter, EditBatch, ProjectEdit, ProjectFile};

    fn workbook() -> Document {
        Document::from_delimited(
            b",,Column1,Column2,001,FALSE\r\n1,2,3,4,5,6\r\n",
            Delimiter::Csv,
            "Orders",
        )
        .unwrap()
    }

    fn add(range: &str) -> Value {
        json!({"op":"add_table","sheet":"sheet-1","id":"orders","range":range})
    }

    fn patch(range: &str) -> Value {
        json!({"op":"set_table","sheet":"sheet-1","id":"orders","range":range})
    }

    fn edit(address: &str, input: &str) -> Value {
        json!({"op":"set_cell","sheet":"sheet-1","cell":address,"input":input})
    }

    #[test]
    fn normalizes_left_to_right_and_preserves_untouched_headers() {
        let mut doc = workbook();
        doc.edit(&[add("A1:F2"), edit("F2", "=SUM(A2:E2)")])
            .unwrap();
        let table = doc.sheet_table("sheet-1", "orders").unwrap();
        assert_eq!(
            table["table"]["columns"],
            json!(["Column1", "Column2", "Column12", "Column22", "1", "FALSE"])
        );
        assert_eq!(table["table"]["name"], "Table1");
        assert_eq!(table["rows"][0][5]["value"], 15.0);
        assert_eq!(
            doc.sheet_range("sheet-1", "E1:F1").unwrap()["rows"][0][0]["value"],
            "1"
        );
        assert_eq!(
            doc.sheet_range("sheet-1", "E1:F1").unwrap()["rows"][0][1]["value"],
            "FALSE"
        );

        doc.edit(&[
            edit("A1", "column2"),
            json!({"op":"clear_range","sheet":"sheet-1","range":"C1:D1"}),
        ])
        .unwrap();
        assert_eq!(
            doc.sheet_table("sheet-1", "orders").unwrap()["table"]["columns"],
            json!(["column23", "Column2", "Column3", "Column4", "1", "FALSE"])
        );
        doc.edit(&[json!({"op":"set_range","sheet":"sheet-1","start":"A1","values":[["Item","Item",null,"item"]]})]).unwrap();
        assert_eq!(
            doc.sheet_table("sheet-1", "orders").unwrap()["table"]["columns"],
            json!(["Item", "Item2", "Column3", "item3", "1", "FALSE"])
        );
        doc.edit(&[edit("E1", "'001")]).unwrap();
        assert_eq!(
            doc.sheet_table("sheet-1", "orders").unwrap()["table"]["columns"][4],
            "001"
        );
        assert_eq!(
            doc.sheet_range("sheet-1", "E1").unwrap()["rows"][0][0]["value"],
            "001"
        );
    }

    #[test]
    fn resize_preserves_address_identity_and_persistence() {
        let mut doc = workbook();
        doc.edit(&[add("C1:E2"), patch("B1:F3"), edit("G1", "outside")])
            .unwrap();
        let expected = doc.sheet_table("sheet-1", "orders").unwrap();
        assert_eq!(
            expected["table"]["columns"],
            json!(["Column3", "Column1", "Column2", "1", "FALSE"])
        );
        let persisted = serde_json::to_value(&doc).unwrap();
        let restored = serde_json::from_value::<Document>(persisted.clone()).unwrap();
        assert_eq!(restored.sheet_table("sheet-1", "orders").unwrap(), expected);
        let mut invalid = persisted;
        invalid["docs"]["sheets"][0]["cells"]["C1"] = json!("=5");
        assert!(serde_json::from_value::<Document>(invalid).is_err());

        let path = std::env::temp_dir().join(format!("liris-table-history-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let project = ProjectFile::new(path.join("project.json"));
        project.create(restored).unwrap();
        project
            .update(
                Some(0),
                ProjectEdit::Batch(
                    EditBatch::try_from(vec![json!({
                        "op":"remove_table","sheet":"sheet-1","id":"orders"
                    })])
                    .unwrap(),
                ),
            )
            .unwrap();
        let removed = project.read().unwrap();
        assert!(removed.document.sheet_table("sheet-1", "orders").is_err());
        assert_eq!(
            removed.document.sheet_range("sheet-1", "G1").unwrap()["rows"][0][0]["value"],
            "outside"
        );
        let undone = project.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(
            undone.document.sheet_table("sheet-1", "orders").unwrap(),
            expected
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn rejects_overlap_names_spill_headers_and_formula_header_edits_atomically() {
        let mut doc = workbook();
        doc.edit(&[add("A1:C2"), edit("A4", "=SEQUENCE(1,4)")])
            .unwrap();
        let untouched = doc.inspect();
        let mut duplicate = add("D1:F2");
        duplicate["id"] = json!("copy");
        duplicate["name"] = json!("table1");
        for bad in [
            duplicate,
            json!({"op":"add_table","sheet":"sheet-1","id":"copy","range":"C1:F2"}),
            json!({"op":"add_table","sheet":"sheet-1","id":"copy","range":"B4:C5"}),
            json!({"op":"add_table","sheet":"sheet-1","id":"copy","range":"D6:F7","name":"XFD1048576"}),
            json!({"op":"add_table","sheet":"sheet-1","id":"copy","range":"D6:F7","name":"R1C1"}),
            patch("A2:C3"),
            patch("E1:F2"),
            edit("B1", "=2"),
        ] {
            assert!(doc.edit(&[edit("B2", "999"), bad]).is_err());
            assert_eq!(doc.inspect(), untouched);
        }
    }

    #[test]
    fn all_32_tables_can_be_created_together_when_no_formula_can_spill() {
        let mut doc = workbook();
        let edits = (0..GRID_MAX_TABLES)
            .map(|i| {
                let mut op = add(&format!("A{}:A{}", i * 2 + 10, i * 2 + 11));
                op["id"] = json!(format!("table-{i}"));
                op
            })
            .collect::<Vec<_>>();
        doc.edit(&edits).unwrap();
        assert_eq!(
            doc.sheet_table("sheet-1", "table-31").unwrap()["table"]["name"],
            "Table32"
        );
        let mut next = add("A200:A201");
        next["id"] = json!("one-too-many");
        assert!(doc.edit(&[next]).is_err());
    }
}
