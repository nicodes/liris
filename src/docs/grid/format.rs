//! Sparse cell styles, independent of stored inputs and computed values.

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::{Address, Cell, Range, Scalar, Sheet};
use crate::{Document, present};

mod custom;

/// Maximum styled addresses across all sheets, including blank cells.
pub const GRID_MAX_STYLED_CELLS: usize = 16_384;
/// Maximum fractional digits in a formatted grid value.
pub const GRID_MAX_DECIMALS: u8 = 9;
const MAX_FORMAT_WORK: usize = 4 * GRID_MAX_STYLED_CELLS;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::docs::grid) enum Alignment {
    #[default]
    Auto,
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::docs::grid) enum NumberFormat {
    #[default]
    General,
    Number,
    Percent,
    Currency,
    Custom,
}

fn is_auto(alignment: &Alignment) -> bool {
    *alignment == Alignment::Auto
}

fn is_general(format: &NumberFormat) -> bool {
    *format == NumberFormat::General
}

fn default_precision(decimals: &Option<u8>) -> bool {
    decimals.is_none_or(|value| value == 2)
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::grid) struct CellStyle {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::docs::grid) bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::docs::grid) italic: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::docs::grid) underline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::docs::grid) strike: bool,
    #[serde(
        default,
        deserialize_with = "stored_color",
        skip_serializing_if = "Option::is_none"
    )]
    pub(in crate::docs::grid) color: Option<String>,
    #[serde(
        default,
        deserialize_with = "stored_color",
        skip_serializing_if = "Option::is_none"
    )]
    pub(in crate::docs::grid) fill: Option<String>,
    #[serde(default, skip_serializing_if = "is_auto")]
    pub(in crate::docs::grid) align: Alignment,
    #[serde(default, skip_serializing_if = "is_general")]
    pub(in crate::docs::grid) number_format: NumberFormat,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "default_precision"
    )]
    pub(in crate::docs::grid) decimals: Option<u8>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(in crate::docs::grid) format_code: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(in crate::docs::grid) xlsx_format_id: Option<u8>,
}

impl CellStyle {
    pub(in crate::docs::grid) fn validate(&self) -> Result<(), String> {
        if self
            .decimals
            .is_some_and(|digits| digits > GRID_MAX_DECIMALS)
        {
            return Err(format!(
                "grid decimals must be from 0 to {GRID_MAX_DECIMALS}"
            ));
        }
        if self.number_format == NumberFormat::General && self.decimals.is_some() {
            return Err("general number format does not accept decimals".into());
        }
        if self.number_format == NumberFormat::Custom {
            if self.decimals.is_some()
                || self.format_code.is_some() == self.xlsx_format_id.is_some()
            {
                return Err("custom number formats require one code or XLSX built-in ID and no separate decimal setting".into());
            }
            if let Some(code) = &self.format_code {
                custom::validate_code(code)?;
            }
            if self
                .xlsx_format_id
                .is_some_and(|id| !(1..164).contains(&id))
            {
                return Err("XLSX built-in format ID must be from 1 through 163".into());
            }
        } else if self.format_code.is_some() || self.xlsx_format_id.is_some() {
            return Err("number format codes and XLSX format IDs require custom formatting".into());
        }
        for color in [&self.color, &self.fill].into_iter().flatten() {
            if !is_rgb(color) {
                return Err("stored grid color and fill must be #RRGGBB".into());
            }
        }
        Ok(())
    }
}

pub(super) fn is_rgb(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn stored_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = String::deserialize(deserializer)?;
    if !is_rgb(&value) {
        return Err(de::Error::custom(
            "stored grid color and fill must be #RRGGBB",
        ));
    }
    Ok(Some(value.to_ascii_uppercase()))
}

pub(super) fn deserialize_styles<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<Address, CellStyle>, D::Error> {
    struct StylesVisitor;

    impl<'de> de::Visitor<'de> for StylesVisitor {
        type Value = BTreeMap<Address, CellStyle>;

        fn expecting(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
            output.write_str("a sparse map of canonical cell addresses to styles")
        }

        fn visit_map<A: de::MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut styles = BTreeMap::new();
            while let Some((address, mut style)) = entries.next_entry::<Address, CellStyle>()? {
                if styles.len() >= GRID_MAX_STYLED_CELLS {
                    return Err(de::Error::custom("sheet exceeds the styled cell budget"));
                }
                style.validate().map_err(de::Error::custom)?;
                if style.decimals == Some(2) {
                    style.decimals = None;
                }
                if style == CellStyle::default() {
                    return Err(de::Error::custom("stored grid styles must be nondefault"));
                }
                if styles.insert(address, style).is_some() {
                    return Err(de::Error::custom("duplicate stored grid style address"));
                }
            }
            Ok(styles)
        }
    }

    deserializer.deserialize_map(StylesVisitor)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FormatRange {
    sheet: String,
    range: String,
    #[serde(default, deserialize_with = "present")]
    bold: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    italic: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    underline: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    strike: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    color: Option<String>,
    #[serde(default, deserialize_with = "present")]
    fill: Option<String>,
    #[serde(default, deserialize_with = "present")]
    align: Option<Alignment>,
    #[serde(default, deserialize_with = "present")]
    number_format: Option<NumberFormat>,
    #[serde(default, deserialize_with = "present")]
    decimals: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    format_code: Option<String>,
    #[serde(default, deserialize_with = "present")]
    clear: Option<bool>,
}

impl FormatRange {
    fn validate(&self) -> Result<(), String> {
        let has_attributes = self.bold.is_some()
            || self.italic.is_some()
            || self.underline.is_some()
            || self.strike.is_some()
            || self.color.is_some()
            || self.fill.is_some()
            || self.align.is_some()
            || self.number_format.is_some()
            || self.decimals.is_some()
            || self.format_code.is_some();
        match self.clear {
            Some(false) => return Err("clear must be true when specified".into()),
            Some(true) if has_attributes => {
                return Err("clear is mutually exclusive with formatting attributes".into());
            }
            None if !has_attributes => {
                return Err("format_range requires a formatting attribute or clear:true".into());
            }
            _ => {}
        }
        for value in [&self.color, &self.fill].into_iter().flatten() {
            if value != "auto" && !is_rgb(value) {
                return Err("grid color and fill must be #RRGGBB or auto".into());
            }
        }
        let format = if let Some(code) = &self.format_code {
            custom::validate_code(code)?;
            if custom::Pattern::parse(&code.to_ascii_lowercase()).is_none() {
                return Err(format!(
                    "Unsupported custom number format {code:?}. Use a decimal mask or a supported date or time format."
                ));
            }
            if self
                .number_format
                .is_some_and(|format| format != NumberFormat::Custom)
            {
                return Err(
                    "format_code cannot be combined with a non-custom number format".into(),
                );
            }
            NumberFormat::Custom
        } else {
            self.number_format.unwrap_or(NumberFormat::Number)
        };
        let style = CellStyle {
            number_format: format,
            format_code: self.format_code.clone(),
            decimals: self.decimals,
            ..CellStyle::default()
        };
        style.validate()
    }

    fn apply(&self, mut style: CellStyle) -> CellStyle {
        style.bold = self.bold.unwrap_or(style.bold);
        style.italic = self.italic.unwrap_or(style.italic);
        style.underline = self.underline.unwrap_or(style.underline);
        style.strike = self.strike.unwrap_or(style.strike);
        for (patch, target) in [
            (&self.color, &mut style.color),
            (&self.fill, &mut style.fill),
        ] {
            if let Some(value) = patch {
                *target = (value != "auto").then(|| value.to_ascii_uppercase());
            }
        }
        style.align = self.align.unwrap_or(style.align);
        if let Some(code) = &self.format_code {
            style.number_format = NumberFormat::Custom;
            style.format_code = Some(code.clone());
            style.xlsx_format_id = None;
            style.decimals = None;
        } else if let Some(format) = self.number_format {
            style.number_format = format;
            style.format_code = None;
            style.xlsx_format_id = None;
        } else if self.decimals.is_some() && style.number_format == NumberFormat::General {
            style.number_format = NumberFormat::Number;
        }
        if style.number_format == NumberFormat::General {
            style.decimals = None;
        } else if let Some(digits) = self.decimals {
            style.decimals = (digits != 2).then_some(digits);
        }
        style
    }
}

impl Document {
    pub(crate) fn format_range(
        &mut self,
        edit: FormatRange,
        work: &mut usize,
    ) -> Result<(), String> {
        edit.validate()?;
        let range = Range::parse(&edit.range)?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        *work += range.area();
        if *work > MAX_FORMAT_WORK {
            return Err("batch exceeds the grid formatting work limit".into());
        }
        let mut count: usize = docs.sheets.iter().map(|sheet| sheet.styles.len()).sum();
        let styles = &mut docs.sheets[index].styles;
        for address in range.cells() {
            let old = styles.remove(&address);
            count -= usize::from(old.is_some());
            if edit.clear == Some(true) {
                continue;
            }
            if edit.decimals.is_some()
                && edit.number_format.is_none()
                && old
                    .as_ref()
                    .is_some_and(|style| style.number_format == NumberFormat::Custom)
            {
                return Err("Change the custom format code or choose a standard number format before setting decimals.".into());
            }
            let style = edit.apply(old.unwrap_or_default());
            style.validate()?;
            if style != CellStyle::default() {
                count += 1;
                if count > GRID_MAX_STYLED_CELLS {
                    return Err(format!(
                        "document exceeds the {GRID_MAX_STYLED_CELLS} styled cell limit"
                    ));
                }
                styles.insert(address, style);
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub(super) struct CellView<'a> {
    #[serde(flatten)]
    cell: &'a Cell,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_warning: Option<&'static str>,
}

impl Sheet {
    pub(super) fn view_cell<'a>(&self, address: Address, cell: &'a Cell) -> CellView<'a> {
        let mut display = None;
        let mut display_warning = None;
        if let Some(style) = self.styles.get(&address) {
            if style.number_format == NumberFormat::Custom {
                if let Some(code) = &style.format_code
                    && let Some(pattern) = custom::Pattern::parse(&code.to_ascii_lowercase())
                {
                    if let Scalar::Number(value) = cell.value {
                        display = pattern.display(value);
                        if display.is_none() {
                            display = Some("########".into());
                            display_warning =
                                Some("Value is outside the supported Excel 1900 date/time range.");
                        }
                    }
                } else {
                    display_warning =
                        Some("Unsupported imported number format. The raw value is shown.");
                }
            } else if style.number_format != NumberFormat::General
                && let Scalar::Number(value) = cell.value
            {
                display = number_display(value, style.number_format, style.decimals.unwrap_or(2));
            }
        }
        CellView {
            cell,
            display,
            display_warning,
        }
    }
}

fn decimal_digits(value: f64, shift: i32, decimals: u8) -> Option<(Vec<u8>, usize)> {
    if !value.is_finite() {
        return None;
    }
    // Work on the shortest decimal representation of the number. This
    // resolves decimal ties such as 1.005 and keeps percentages finite
    // even when binary floating-point multiplication by 100 would overflow.
    let decimal = value.abs().to_string();
    let (mantissa, exponent) =
        decimal
            .split_once(['e', 'E'])
            .map_or((decimal.as_str(), 0), |(left, right)| {
                (
                    left,
                    right.parse::<i32>().expect("valid formatted exponent"),
                )
            });
    let point = mantissa.find('.').unwrap_or(mantissa.len()) as i32 + exponent + shift;
    let mut integer_digits = point.max(1) as usize;
    let keep = integer_digits + usize::from(decimals);
    let mut digits = vec![b'0'; (1 - point).max(0) as usize];
    digits.extend(mantissa.bytes().filter(u8::is_ascii_digit));
    let round_up = digits.get(keep).is_some_and(|&next| next >= b'5');
    digits.resize(keep, b'0');
    if round_up {
        let mut carry = true;
        for digit in digits.iter_mut().rev() {
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                carry = false;
                break;
            }
        }
        if carry {
            digits.insert(0, b'1');
            integer_digits += 1;
        }
    }
    Some((digits, integer_digits))
}

fn number_display(value: f64, format: NumberFormat, decimals: u8) -> Option<String> {
    let shift = if format == NumberFormat::Percent {
        2
    } else {
        0
    };
    let (digits, integer_digits) = decimal_digits(value, shift, decimals)?;
    let start = digits[..integer_digits]
        .iter()
        .position(|&digit| digit != b'0')
        .unwrap_or(integer_digits - 1);
    let mut output = String::new();
    if value < 0.0 && digits.iter().any(|&digit| digit != b'0') {
        output.push('-');
    }
    if format == NumberFormat::Currency {
        output.push('$');
    }
    for (index, &digit) in digits.iter().enumerate().take(integer_digits).skip(start) {
        if format == NumberFormat::Currency
            && index > start
            && (integer_digits - index).is_multiple_of(3)
        {
            output.push(',');
        }
        output.push(char::from(digit));
    }
    if decimals > 0 {
        output.push('.');
        output.extend(digits[integer_digits..].iter().copied().map(char::from));
    }
    if format == NumberFormat::Percent {
        output.push('%');
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn workbook() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[json!({"op":"add_sheet","id":"ledger","name":"Ledger"})])
            .unwrap();
        doc
    }

    #[test]
    fn custom_formats_preserve_typed_inputs_and_formulas_through_xlsx() {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"parts","name":"Parts"}),
            json!({"op":"set_range","sheet":"parts","start":"A1","values":[
                [17,17,0,59,60,61,0.625,2958466],
                ["'0017","=A1+1",-1,59.999999,60.5,45321.625,0.999999,2958465],
            ]}),
            json!({"op":"format_range","sheet":"parts","range":"A1:A2","format_code":"00000"}),
            json!({"op":"format_range","sheet":"parts","range":"B1:B2","format_code":"000.00"}),
            json!({"op":"format_range","sheet":"parts","range":"C1:E2","format_code":"yyyy-mm-dd"}),
            json!({"op":"format_range","sheet":"parts","range":"F1:F2","format_code":"yyyy-mm-dd hh:mm:ss"}),
            json!({"op":"format_range","sheet":"parts","range":"G1:G2","format_code":"hh:mm:ss"}),
            json!({"op":"format_range","sheet":"parts","range":"H1:H2","format_code":"yyyy-mm-dd"}),
        ]).unwrap();
        let view = doc.sheet_range("parts", "A1:H2").unwrap();
        let display = |row: usize, col: usize| view["rows"][row][col]["display"].as_str().unwrap();
        assert_eq!(display(0, 0), "00017");
        assert_eq!(view["rows"][0][0]["value"], 17.0);
        assert_eq!(view["rows"][1][0]["value"], "0017");
        assert!(view["rows"][1][0].get("display").is_none());
        assert_eq!(display(1, 1), "018.00");
        assert_eq!(view["rows"][1][1]["input"], "=A1+1");
        assert_eq!(display(0, 2), "1900-01-00");
        assert_eq!(display(0, 3), "1900-02-28");
        assert_eq!(display(0, 4), "1900-02-29");
        assert_eq!(display(0, 5), "1900-03-01 00:00:00");
        assert_eq!(display(1, 2), "########");
        assert!(view["rows"][1][2]["display_warning"].is_string());
        assert_eq!(display(1, 3), "1900-02-29");
        assert_eq!(display(1, 5), "2024-01-30 15:00:00");
        assert_eq!(display(0, 6), "15:00:00");
        assert_eq!(display(1, 6), "00:00:00");
        assert_eq!(display(0, 7), "########");
        assert_eq!(display(1, 7), "9999-12-31");

        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        let actual = reopened.sheet_range("sheet-1", "A1:H2").unwrap();
        assert_eq!(actual["styles"], view["styles"]);
        for row in 0..2 {
            for col in 0..8 {
                assert_eq!(
                    actual["rows"][row][col]["value"],
                    view["rows"][row][col]["value"]
                );
                assert_eq!(
                    actual["rows"][row][col]["display"],
                    view["rows"][row][col]["display"]
                );
            }
        }

        for patch in [
            json!({"op":"format_range","sheet":"parts","range":"A1","format_code":"[h]:mm"}),
            json!({"op":"format_range","sheet":"parts","range":"A1","format_code":"0.0;[Red](0.0)"}),
            json!({"op":"format_range","sheet":"parts","range":"A1","format_code":"000","decimals":1}),
            json!({"op":"format_range","sheet":"parts","range":"A1","decimals":2}),
        ] {
            assert!(doc.edit(&[patch]).is_err());
            assert_eq!(doc.sheet_range("parts", "A1:H2").unwrap(), view);
        }
    }

    #[test]
    fn range_styles_are_sparse_and_independent_of_formulas_spills_and_delimited_values() {
        let mut doc = workbook();
        doc.edit(&[
            json!({"op":"set_range","sheet":"ledger","start":"A1","values":[[-1234.55,"=-A1","=SEQUENCE(1,2,0.1,0.05)"]]}),
            json!({"op":"format_range","sheet":"ledger","range":"$A$1:$E$1","bold":true,"color":"#aa12ef","fill":"#12be60","align":"right","number_format":"currency"}),
            json!({"op":"format_range","sheet":"ledger","range":"C1:D1","italic":true,"number_format":"percent","decimals":1}),
        ]).unwrap();
        let out = doc.inspect();
        let sheet = &out["docs"]["sheets"][0];
        assert_eq!(sheet["cells"]["A1"]["display"], "-$1,234.55");
        assert_eq!(sheet["cells"]["B1"]["value"], 1234.55);
        assert_eq!(sheet["cells"]["B1"]["display"], "$1,234.55");
        assert_eq!(sheet["cells"]["C1"]["display"], "10.0%");
        assert_eq!(sheet["cells"]["D1"]["display"], "15.0%");
        assert_eq!(sheet["cells"]["D1"]["spill_from"], "C1");
        assert!(sheet["cells"].get("E1").is_none());
        assert_eq!(
            sheet["styles"]["E1"],
            json!({"bold":true,"color":"#AA12EF","fill":"#12BE60","align":"right","number_format":"currency"})
        );
        let range = doc.sheet_range("ledger", "C1:E1").unwrap();
        assert_eq!(range["rows"][0][1]["display"], "15.0%");
        assert!(range["rows"][0][2].is_null());
        assert!(range["styles"].get("B1").is_none());
        assert_eq!(range["styles"]["E1"], sheet["styles"]["E1"]);
        let csv = doc
            .export_delimited(super::super::Delimiter::Csv, Some("ledger"))
            .unwrap();
        assert!(
            String::from_utf8(csv)
                .unwrap()
                .starts_with("-1234.55,1234.55,0.1,")
        );
        doc.edit(&[json!({"op":"clear_range","sheet":"ledger","range":"A1:D1"})])
            .unwrap();
        let range = doc.sheet_range("ledger", "A1:E1").unwrap();
        assert_eq!(range["styles"], sheet["styles"]);
        assert_eq!(range["rows"], json!([[null, null, null, null, null]]));
    }

    #[test]
    fn partial_edits_reset_defaults_and_preserve_legacy_schema() {
        let mut doc = workbook();
        let original = serde_json::to_value(&doc).unwrap();
        assert!(original["docs"]["sheets"][0].get("styles").is_none());
        doc.edit(&[
            json!({"op":"set_cell","sheet":"ledger","cell":"A1","input":"1.005"}),
            json!({"op":"format_range","sheet":"ledger","range":"A1","decimals":2,"bold":true,"underline":true,"strike":true,"fill":"#112233"}),
        ]).unwrap();
        let range = doc.sheet_range("ledger", "A1").unwrap();
        assert_eq!(range["rows"][0][0]["display"], "1.01");
        assert_eq!(
            range["styles"]["A1"],
            json!({"number_format":"number","bold":true,"underline":true,"strike":true,"fill":"#112233"})
        );
        doc.edit(&[
            json!({"op":"format_range","sheet":"ledger","range":"A1","bold":false,"fill":"auto","number_format":"general"}),
        ]).unwrap();
        let range = doc.sheet_range("ledger", "A1").unwrap();
        assert!(range["rows"][0][0].get("display").is_none());
        assert_eq!(
            range["styles"]["A1"],
            json!({"underline":true,"strike":true})
        );
        let stored = serde_json::to_value(&doc).unwrap();
        let mut reopened: Document = serde_json::from_value(stored).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        reopened
            .edit(&[json!({"op":"format_range","sheet":"ledger","range":"A1","clear":true})])
            .unwrap();
        assert!(
            reopened
                .sheet_range("ledger", "A1")
                .unwrap()
                .get("styles")
                .is_none()
        );
        assert_eq!(
            reopened.sheet_range("ledger", "A1").unwrap()["rows"][0][0]["input"],
            "1.005"
        );
    }

    #[test]
    fn decimal_rendering_rounds_ties_and_formats_very_large_percentages() {
        use NumberFormat::*;
        for (number, format, digits, display) in [
            (1.005, Number, 2, "1.01"),
            (-1.005, Currency, 2, "-$1.01"),
            (-0.00001, Currency, 2, "$0.00"),
            (999.995, Currency, 2, "$1,000.00"),
            (-1234.55, Number, 2, "-1234.55"),
            (-1234.55, Percent, 2, "-123455.00%"),
            (0.00005, Percent, 2, "0.01%"),
            (2.5, Number, 0, "3"),
            (-2.5, Number, 0, "-3"),
            (1e-308, Number, 9, "0.000000000"),
        ] {
            assert_eq!(
                number_display(number, format, digits).as_deref(),
                Some(display)
            );
        }
        let large = number_display(f64::MAX, Percent, 2).unwrap();
        assert!(large.starts_with("17976931348623157"));
        assert!(large.ends_with("000.00%"));
        assert_eq!(large.len(), 315);
    }

    #[test]
    fn malformed_edits_rollback_and_blank_cell_styles_count_toward_workbook_limit() {
        let mut doc = workbook();
        let baseline = doc.inspect();
        for payload in [
            json!({"bold":null}),
            json!({"bold":"true"}),
            json!({"align":"middle"}),
            json!({"fill":"#+abcde"}),
            json!({"decimals":10}),
            json!({"decimals":1.5}),
            json!({"decimals":1,"number_format":"general"}),
            json!({"clear":false}),
            json!({"clear":true,"italic":false}),
            json!({}),
        ] {
            let mut edit = json!({"op":"format_range","sheet":"ledger","range":"A1"});
            edit.as_object_mut()
                .unwrap()
                .extend(payload.as_object().unwrap().clone());
            assert!(
                doc.edit(&[
                    json!({"op":"set_cell","sheet":"ledger","cell":"B1","input":"42"}),
                    edit.clone()
                ])
                .is_err(),
                "{edit}"
            );
            assert_eq!(doc.inspect(), baseline);
        }
        let full = format_edits("A1:IV64", true);
        doc.edit(&[json!({"op":"add_sheet","id":"extra"}), full.clone()])
            .unwrap();
        assert_eq!(
            doc.inspect()["docs"]["sheets"][0]["styles"]
                .as_object()
                .unwrap()
                .len(),
            GRID_MAX_STYLED_CELLS
        );
        assert!(
            doc.inspect()["docs"]["sheets"][0]["cells"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        let extra = json!({"op":"format_range","sheet":"extra","range":"A1","strike":true});
        assert!(
            doc.edit(std::slice::from_ref(&extra))
                .unwrap_err()
                .contains("styled cell limit")
        );
        assert!(
            doc.edit(&vec![full; 5])
                .unwrap_err()
                .contains("formatting work limit")
        );
        doc.edit(&[
            json!({"op":"format_range","sheet":"ledger","range":"A1","clear":true}),
            extra,
        ])
        .unwrap();
    }

    fn format_edits(range: &str, bold: bool) -> Value {
        json!({"op":"format_range","sheet":"ledger","range":range,"bold":bold})
    }

    #[test]
    fn malformed_persisted_styles_are_rejected() {
        let doc = workbook();
        let stored = serde_json::to_value(&doc).unwrap();
        for styles in [
            json!({"a1":{"bold":true}}),
            json!({"A1":{}}),
            json!({"A1":{"color":null}}),
            json!({"A1":{"color":"auto"}}),
            json!({"A1":{"unknown":true}}),
            json!({"A1":{"decimals":1}}),
            json!({"A1":{"number_format":"currency","decimals":10}}),
        ] {
            let mut invalid = stored.clone();
            invalid["docs"]["sheets"][0]["styles"] = styles;
            assert!(serde_json::from_value::<Document>(invalid).is_err());
        }
        let mut duplicate = stored;
        duplicate["docs"]["sheets"][0]["styles"] = json!({"A1":{"bold":true}});
        let duplicate = duplicate.to_string().replace(
            "\"A1\":{\"bold\":true}",
            "\"A1\":{\"bold\":true},\"A1\":{\"italic\":true}",
        );
        assert!(serde_json::from_str::<Document>(&duplicate).is_err());
    }
}
