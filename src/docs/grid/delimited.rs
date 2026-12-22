//! UTF-8 CSV and TSV exchange for calculated document sheets.

use super::{
    Address, CalculatedCells, Cell, GRID_MAX_CELLS, GRID_MAX_COLUMNS, GRID_MAX_INPUT_BYTES,
    GRID_MAX_ROWS, GRID_MAX_TOTAL_INPUT_BYTES, Scalar, Sheet, evaluate::inferred_scalar,
    validate_input, validate_name,
};
use crate::{Document, MAX_FILE_BYTES, valid_layer_id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum input size for UTF-8 CSV or TSV.
pub const DELIMITED_IMPORT_MAX_BYTES: usize = 4 * 1024 * 1024;
const FIRST_SHEET_ID: &str = "sheet-1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delimiter {
    Csv,
    Tsv,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum CsvSeparator {
    #[default]
    Comma,
    Semicolon,
    Tab,
}

impl CsvSeparator {
    pub(super) fn is_comma(&self) -> bool {
        *self == Self::Comma
    }

    fn byte(self) -> u8 {
        match self {
            Self::Comma => b',',
            Self::Semicolon => b';',
            Self::Tab => b'\t',
        }
    }
}

fn declared_separator(bytes: &[u8]) -> Option<(CsvSeparator, usize)> {
    let end = bytes
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .unwrap_or(bytes.len());
    let separator = match &bytes[..end] {
        b"sep=," => CsvSeparator::Comma,
        b"sep=;" => CsvSeparator::Semicolon,
        b"sep=\t" => CsvSeparator::Tab,
        _ => return None,
    };
    let consumed = match &bytes[end..] {
        [b'\r', b'\n', ..] => end + 2,
        [] => end,
        _ => end + 1,
    };
    Some((separator, consumed))
}

fn sniff_separator(bytes: &[u8]) -> CsvSeparator {
    let mut counts = [0_usize; 3];
    let mut quoted = false;
    let mut content = false;
    let mut chars = bytes.iter().copied().peekable();
    while let Some(byte) = chars.next() {
        match byte {
            b'"' if quoted && chars.peek() == Some(&b'"') => {
                chars.next();
                content = true;
            }
            b'"' => quoted = !quoted,
            b'\r' | b'\n' if !quoted => {
                if content {
                    break;
                }
            }
            b';' | b',' | b'\t' if !quoted => {
                let index = match byte {
                    b';' => 0,
                    b',' => 1,
                    _ => 2,
                };
                counts[index] += 1;
                content = true;
            }
            b' ' if !quoted => {}
            _ => content = true,
        }
    }
    match counts {
        [0, 0, 0] => CsvSeparator::Comma,
        [semi, comma, tab] if tab >= semi && tab >= comma => CsvSeparator::Tab,
        [semi, comma, _] if semi > comma => CsvSeparator::Semicolon,
        _ => CsvSeparator::Comma,
    }
}

enum Boundary {
    NextField,
    NextRow,
    End,
}

struct Reader<'a> {
    remaining: &'a str,
    separator: char,
}

impl<'a> Reader<'a> {
    fn field(&mut self) -> Result<(String, Boundary), String> {
        let value = if let Some(rest) = self.remaining.strip_prefix('"') {
            self.remaining = rest;
            self.quoted()?
        } else {
            let end = self
                .remaining
                .char_indices()
                .find_map(|(index, ch)| {
                    (matches!(ch, '\r' | '\n' | '"') || ch == self.separator).then_some(index)
                })
                .unwrap_or(self.remaining.len());
            let (field, rest) = self.remaining.split_at(end);
            if rest.starts_with('"') {
                return Err("unexpected quote in an unquoted field".into());
            }
            check_field_length(field.len())?;
            self.remaining = rest;
            field.to_owned()
        };
        let (boundary, length) = match self.remaining.as_bytes() {
            _ if self.remaining.starts_with(self.separator) => {
                (Boundary::NextField, self.separator.len_utf8())
            }
            [b'\r', b'\n', ..] => (Boundary::NextRow, 2),
            [b'\r' | b'\n', ..] => (Boundary::NextRow, 1),
            [] => (Boundary::End, 0),
            _ => return Err("expected a separator or record ending after a closing quote".into()),
        };
        self.remaining = &self.remaining[length..];
        Ok((value, boundary))
    }

    fn quoted(&mut self) -> Result<String, String> {
        let mut value = String::new();
        loop {
            let end = self.remaining.find('"').ok_or("unclosed quoted field")?;
            let (part, rest) = self.remaining.split_at(end);
            check_field_length(value.len() + part.len())?;
            value.push_str(part);
            let Some(escaped) = rest.strip_prefix("\"\"") else {
                self.remaining = &rest[1..];
                return Ok(value);
            };
            check_field_length(value.len() + 1)?;
            value.push('"');
            self.remaining = escaped;
        }
    }
}

fn check_field_length(len: usize) -> Result<(), String> {
    if len > GRID_MAX_INPUT_BYTES {
        return Err(format!(
            "delimited field exceeds the {GRID_MAX_INPUT_BYTES} UTF-8 byte cell limit"
        ));
    }
    Ok(())
}

pub(super) fn split_record(
    value: &str,
    separator: char,
    max_fields: usize,
) -> Result<Vec<String>, String> {
    let mut reader = Reader {
        remaining: value,
        separator,
    };
    let mut fields = Vec::new();
    loop {
        let (field, boundary) = reader.field()?;
        fields.push(field);
        match boundary {
            Boundary::End => return Ok(fields),
            Boundary::NextRow => return Err("line breaks must be inside quoted fields".into()),
            Boundary::NextField if fields.len() >= max_fields => {
                return Err("split output exceeds the sheet column bounds".into());
            }
            Boundary::NextField => {}
        }
    }
}

pub(super) fn literal_input(mut value: String, as_text: bool) -> String {
    let needs_escape = if as_text {
        inferred_scalar(&value).is_some()
    } else {
        value.trim() != value
    };
    if value.starts_with(['=', '\'']) || needs_escape {
        value.insert(0, '\'');
    }
    value
}

/// A parsed, validated CSV or TSV sheet awaiting attachment to a project.
pub struct SheetImport(Sheet);

impl SheetImport {
    pub(crate) fn new(
        bytes: &[u8],
        format: Delimiter,
        id: &str,
        name: Option<&str>,
        as_text: bool,
    ) -> Result<Self, String> {
        if !valid_layer_id(id) {
            return Err(format!("invalid sheet ID {id:?}"));
        }
        let name = name.unwrap_or(id);
        validate_name(name)?;
        if bytes.len() > DELIMITED_IMPORT_MAX_BYTES {
            return Err("delimited input exceeds 4 MiB".into());
        }
        let utf8 = std::str::from_utf8(bytes)
            .map_err(|error| format!("invalid UTF-8 in delimited input: {error}"))?;
        let remaining = utf8.strip_prefix('\u{feff}').unwrap_or(utf8);
        let (separator, consumed) = match format {
            Delimiter::Csv => declared_separator(remaining.as_bytes())
                .unwrap_or_else(|| (sniff_separator(remaining.as_bytes()), 0)),
            Delimiter::Tsv => (CsvSeparator::Tab, 0),
        };
        let mut reader = Reader {
            remaining: &remaining[consumed..],
            separator: char::from(separator.byte()),
        };
        let mut cells = BTreeMap::new();
        let mut input_bytes = 0;
        let mut row = 0;
        while !reader.remaining.is_empty() {
            if row == GRID_MAX_ROWS {
                return Err(format!("delimited input exceeds {GRID_MAX_ROWS} rows"));
            }
            let mut col = 0;
            loop {
                if col == GRID_MAX_COLUMNS {
                    return Err(format!(
                        "delimited row {} exceeds {GRID_MAX_COLUMNS} columns",
                        row + 1
                    ));
                }
                let address = Address::new(row, col);
                let (value, boundary) = reader
                    .field()
                    .map_err(|error| format!("delimited cell {address}: {error}"))?;
                if !value.is_empty() {
                    let input = literal_input(value, as_text);
                    validate_input(&input)
                        .map_err(|error| format!("delimited cell {address}: {error}"))?;
                    input_bytes += input.len();
                    if cells.len() == GRID_MAX_CELLS {
                        return Err(format!(
                            "delimited input exceeds the {GRID_MAX_CELLS} populated grid cell limit"
                        ));
                    }
                    if input_bytes > GRID_MAX_TOTAL_INPUT_BYTES {
                        return Err("delimited input exceeds the 1 MiB grid input limit".into());
                    }
                    cells.insert(address, input);
                }
                if !matches!(boundary, Boundary::NextField) {
                    break;
                }
                col += 1;
            }
            row += 1;
        }
        Ok(Self(Sheet {
            charts: Vec::new(),
            tables: Vec::new(),
            pivots: Vec::new(),
            list_validation: Vec::new(),
            highlight_rules: Vec::new(),
            freeze_panes: Default::default(),
            freeze_import_warning: None,
            range_filter: None,
            views: Vec::new(),
            sparklines: BTreeMap::new(),
            xlsx_source_merges: false,
            manually_hidden_rows: Default::default(),
            outline: Default::default(),
            id: id.to_owned(),
            name: name.to_owned(),
            cells,
            styles: BTreeMap::new(),
            csv_separator: if format == Delimiter::Csv {
                separator
            } else {
                CsvSeparator::Comma
            },
        }))
    }
}

impl Document {
    /// Imports one editable sheet from a UTF-8 CSV or TSV file.
    pub fn from_delimited(bytes: &[u8], format: Delimiter, name: &str) -> Result<Self, String> {
        let imported = SheetImport::new(bytes, format, FIRST_SHEET_ID, Some(name), false)?;
        let mut document = Self::new_docs()?;
        document.apply_sheet_import(imported)?;
        Ok(document)
    }

    pub(crate) fn apply_sheet_import(&mut self, imported: SheetImport) -> Result<(), String> {
        let docs = self.docs.get_or_insert_with(Default::default);
        docs.push_sheet(imported.0)?;
        docs.calculate_grid()
    }

    /// Exports calculated values for a selected sheet, or the first sheet by default.
    pub fn export_delimited(
        &self,
        format: Delimiter,
        sheet: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = match sheet {
            Some(id) => docs.sheet_index(id)?,
            None if docs.sheets.is_empty() => return Err("document has no Docs sheets".into()),
            None => 0,
        };
        if !docs.sheets[index].sparklines.is_empty() {
            return Err("CSV and TSV cannot carry worksheet sparklines. Export as XLSX or remove the sparklines first.".into());
        }
        let cells = &docs.calculated_grid()?[index];
        let separator = match format {
            Delimiter::Csv => docs.sheets[index].csv_separator,
            Delimiter::Tsv => CsvSeparator::Tab,
        };
        let limit = MAX_FILE_BYTES as usize;
        let mut bytes = write_sheet(cells, separator.byte(), limit)?;
        if format == Delimiter::Csv
            && !bytes.is_empty()
            && (declared_separator(&bytes).is_some() || sniff_separator(&bytes) != separator)
        {
            let directive = [b's', b'e', b'p', b'=', separator.byte(), b'\r', b'\n'];
            if bytes.len() > limit - directive.len() {
                return Err(format!("delimited output exceeds {limit} bytes"));
            }
            bytes.splice(..0, directive);
        }
        Ok(bytes)
    }
}

fn used(cell: &Cell) -> bool {
    cell.error.is_some()
        || match &cell.value {
            Scalar::Empty => false,
            Scalar::Text(text) => !text.is_empty(),
            _ => true,
        }
}

fn write_sheet(cells: &CalculatedCells, separator: u8, limit: usize) -> Result<Vec<u8>, String> {
    let extent = cells
        .iter()
        .filter(|(_, cell)| used(cell))
        .map(|(address, _)| (address.row() + 1, address.col() + 1))
        .reduce(|(rows, cols), (row, col)| (rows.max(row), cols.max(col)));
    let Some((rows, cols)) = extent else {
        return Ok(Vec::new());
    };
    if u64::from(rows) * u64::from(cols) > GRID_MAX_CELLS as u64 {
        return Err(format!(
            "delimited used area exceeds the {GRID_MAX_CELLS} cell limit"
        ));
    }

    let mut writer = Writer {
        bytes: Vec::new(),
        separator,
        limit,
    };
    for row in 0..rows {
        for col in 0..cols {
            if col != 0 {
                writer.append(&[separator])?;
            }
            if let Some(cell) = cells.get(&Address::new(row, col)) {
                if let Some(error) = cell.error {
                    let code = serde_json::to_value(error).map_err(|error| error.to_string())?;
                    writer.field(code.as_str().ok_or("invalid cell error code")?)?;
                } else {
                    match &cell.value {
                        Scalar::Number(value) => writer.field(&value.to_string())?,
                        Scalar::Text(value) => writer.field(value)?,
                        Scalar::Bool(true) => writer.field("TRUE")?,
                        Scalar::Bool(false) => writer.field("FALSE")?,
                        Scalar::Empty => {}
                    }
                }
            }
        }
        writer.append(b"\r\n")?;
    }
    Ok(writer.bytes)
}

struct Writer {
    bytes: Vec<u8>,
    separator: u8,
    limit: usize,
}

impl Writer {
    fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(format!("delimited output exceeds {} bytes", self.limit));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn field(&mut self, value: &str) -> Result<(), String> {
        if !value.starts_with('\u{feff}')
            && !value
                .bytes()
                .any(|byte| matches!(byte, b'\r' | b'\n' | b'"') || byte == self.separator)
        {
            return self.append(value.as_bytes());
        }
        self.append(b"\"")?;
        let mut parts = value.split('"');
        if let Some(part) = parts.next() {
            self.append(part.as_bytes())?;
        }
        for part in parts {
            self.append(b"\"\"")?;
            self.append(part.as_bytes())?;
        }
        self.append(b"\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn imports_ragged_utf8_with_all_record_endings_and_literal_formula_prefixes() {
        let csv = "\u{feff}\"Café, snow\",\"a\"\"b\",TRUE\r\n=1+2,'pear,\"line one\r\nline two\"\r  42  ,37,\n";
        let doc = Document::from_delimited(csv.as_bytes(), Delimiter::Csv, "Trip").unwrap();
        let cells = doc.sheet_range(FIRST_SHEET_ID, "A1:C4").unwrap();
        assert_eq!(cells["rows"][0][0]["value"], "Café, snow");
        assert_eq!(cells["rows"][0][1]["value"], "a\"b");
        assert_eq!(cells["rows"][0][2]["value"], true);
        assert_eq!(cells["rows"][1][0]["value"], "=1+2");
        assert_eq!(cells["rows"][1][1]["value"], "'pear");
        assert_eq!(cells["rows"][1][2]["value"], "line one\r\nline two");
        assert_eq!(cells["rows"][2][0]["value"], "  42  ");
        assert_eq!(cells["rows"][2][1]["value"].as_f64(), Some(37.0));
        assert!(cells["rows"][2][2].is_null());
        assert_eq!(cells["rows"][3], json!([null, null, null]));
        assert_eq!(
            doc.export_delimited(Delimiter::Csv, None).unwrap(),
            "\"Café, snow\",\"a\"\"b\",TRUE\r\n=1+2,'pear,\"line one\r\nline two\"\r\n  42  ,37,\r\n".as_bytes()
        );
        assert_eq!(
            doc.export_delimited(Delimiter::Tsv, Some(FIRST_SHEET_ID)).unwrap(),
            "Café, snow\t\"a\"\"b\"\tTRUE\r\n=1+2\t'pear\t\"line one\r\nline two\"\r\n  42  \t37\t\r\n".as_bytes()
        );
        for format in [Delimiter::Csv, Delimiter::Tsv] {
            let exported = doc.export_delimited(format, None).unwrap();
            let reopened = Document::from_delimited(&exported, format, "Reopened").unwrap();
            assert_eq!(
                reopened.sheet_range(FIRST_SHEET_ID, "A1:C4").unwrap(),
                cells
            );
        }
        let tab = Document::from_delimited(b"\"tab\there\"\tend\n", Delimiter::Tsv, "Tab").unwrap();
        assert_eq!(
            tab.export_delimited(Delimiter::Tsv, None).unwrap(),
            b"\"tab\there\"\tend\r\n"
        );
    }

    #[test]
    fn rejects_malformed_quotes_invalid_utf8_and_grid_bounds() {
        for bytes in [
            b"\"unclosed".as_slice(),
            b"\"closed\"suffix",
            b"unquoted\"quote",
            b"\"space after\" ,2",
            b"\xff",
        ] {
            assert!(Document::from_delimited(bytes, Delimiter::Csv, "Sheet").is_err());
        }
        let over_columns = b",".repeat(GRID_MAX_COLUMNS as usize);
        assert!(Document::from_delimited(&over_columns, Delimiter::Csv, "Sheet").is_err());
        let over_rows = b"\r".repeat(GRID_MAX_ROWS as usize + 1);
        assert!(Document::from_delimited(&over_rows, Delimiter::Csv, "Sheet").is_err());
        let over_input = b"a".repeat(DELIMITED_IMPORT_MAX_BYTES + 1);
        assert!(Document::from_delimited(&over_input, Delimiter::Csv, "Sheet").is_err());
    }

    #[test]
    fn preserves_payload_bom_and_control_characters_without_emitting_a_file_bom() {
        let payload = "\u{feff}\u{feff}letters\u{0000}\u{0001},\"tab\t CR\r LF\n\"\r\n";
        let csv = Document::from_delimited(payload.as_bytes(), Delimiter::Csv, "Controls").unwrap();
        let range = csv.sheet_range(FIRST_SHEET_ID, "A1:B1").unwrap();
        assert_eq!(
            range["rows"][0][0]["value"],
            "\u{feff}letters\u{0000}\u{0001}"
        );
        assert_eq!(range["rows"][0][1]["value"], "tab\t CR\r LF\n");
        for delimiter in [Delimiter::Csv, Delimiter::Tsv] {
            let output = csv.export_delimited(delimiter, None).unwrap();
            assert_eq!(output.first(), Some(&b'"'));
            assert!(output.ends_with(b"\r\n"));
            let reopened = Document::from_delimited(&output, delimiter, "Round trip").unwrap();
            assert_eq!(
                reopened.sheet_range(FIRST_SHEET_ID, "A1:B1").unwrap(),
                range
            );
        }
    }

    #[test]
    fn csv_detects_separators_and_preserves_them_in_native_projects() {
        for (src, stored, csv, tsv) in [
            (
                b"\r\n\"Name\";\"Price\"\nCoffee;3,56\n".as_slice(),
                "semicolon",
                b";\r\nName;Price\r\nCoffee;3,56\r\n".as_slice(),
                b"\t\r\nName\tPrice\r\nCoffee\t3,56\r\n".as_slice(),
            ),
            (
                b"Item,Type\tQty\nCoffee,Roast\t6\n",
                "tab",
                b"Item,Type\tQty\r\nCoffee,Roast\t6\r\n",
                b"Item,Type\tQty\r\nCoffee,Roast\t6\r\n",
            ),
        ] {
            let doc = Document::from_delimited(src, Delimiter::Csv, "Sheet").unwrap();
            let state = serde_json::to_value(&doc).unwrap();
            assert_eq!(state["docs"]["sheets"][0]["csv_separator"], stored);
            let reopened: Document = serde_json::from_value(state).unwrap();
            assert_eq!(
                reopened.inspect()["docs"]["sheets"][0]["csv_separator"],
                stored
            );
            assert_eq!(
                reopened.export_delimited(Delimiter::Csv, None).unwrap(),
                csv
            );
            assert_eq!(
                reopened.export_delimited(Delimiter::Tsv, None).unwrap(),
                tsv
            );
        }
        let mixed = Document::from_delimited(b"A;B,C\n1;2,3\n", Delimiter::Csv, "Mixed").unwrap();
        let native = serde_json::to_value(&mixed).unwrap();
        assert!(native["docs"]["sheets"][0].get("csv_separator").is_none());
        assert_eq!(
            mixed.inspect()["docs"]["sheets"][0]["csv_separator"],
            "comma"
        );
        assert_eq!(
            mixed.export_delimited(Delimiter::Tsv, None).unwrap(),
            b"A;B\tC\r\n1;2\t3\r\n"
        );
        let explicit = Document::from_delimited(b"A\tB\n", Delimiter::Tsv, "TSV").unwrap();
        assert_eq!(
            explicit.export_delimited(Delimiter::Csv, None).unwrap(),
            b"A,B\r\n"
        );
    }

    #[test]
    fn csv_directives_make_ambiguous_one_column_exports_reopen() {
        for (input, expected) in [
            (
                b"\"A;B\"\n\"C;D\"\n".as_slice(),
                b"sep=,\r\nA;B\r\nC;D\r\n".as_slice(),
            ),
            (b"\"A\tB\"\n", b"sep=,\r\nA\tB\r\n"),
            (
                b"sep=;\rName;Price\nTea;2,5\n",
                b"Name;Price\r\nTea;2,5\r\n",
            ),
            (b"sep=;\nsep=,\n", b"sep=;\r\nsep=,\r\n"),
            (b"sep=\t\nsep=,\n", b"sep=\t\r\nsep=,\r\n"),
        ] {
            let doc = Document::from_delimited(input, Delimiter::Csv, "Sheet").unwrap();
            let bytes = doc.export_delimited(Delimiter::Csv, None).unwrap();
            assert_eq!(bytes, expected);
            let reopened = Document::from_delimited(&bytes, Delimiter::Csv, "Sheet").unwrap();
            assert_eq!(reopened.inspect(), doc.inspect());
        }
        let text =
            Document::from_delimited(b"\"sep=,\"\nhello\n", Delimiter::Csv, "Sheet").unwrap();
        assert_eq!(
            text.export_delimited(Delimiter::Csv, None).unwrap(),
            b"\"sep=,\"\r\nhello\r\n"
        );
    }

    #[test]
    fn exports_calculated_values_and_rejects_dense_sparse_expansion() {
        let mut doc = Document::from_delimited(b"2\t3\n", Delimiter::Tsv, "Table").unwrap();
        doc.set_cell(FIRST_SHEET_ID, "A2", "=A1*B1".to_owned(), &mut 0)
            .unwrap();
        doc.set_cell(FIRST_SHEET_ID, "B2", "=1/0".to_owned(), &mut 0)
            .unwrap();
        doc.docs.as_mut().unwrap().calculate_grid().unwrap();
        assert_eq!(
            doc.export_delimited(Delimiter::Csv, None).unwrap(),
            b"2,3\r\n6,#DIV/0!\r\n"
        );
        let cells = &doc.docs.as_ref().unwrap().calculated_grid().unwrap()[0];
        assert!(write_sheet(cells, b',', 7).is_err());
        doc.set_cell(FIRST_SHEET_ID, "IV65536", "last".to_owned(), &mut 0)
            .unwrap();
        doc.docs.as_mut().unwrap().calculate_grid().unwrap();
        assert!(doc.export_delimited(Delimiter::Tsv, None).is_err());
    }
}
