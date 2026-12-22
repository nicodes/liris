use super::*;

struct SharedFormula {
    anchor: Address,
    range: Range,
    input: String,
}

impl SharedFormula {
    fn read(node: Node<'_, '_>, address: Address, range: &str) -> Result<Self, String> {
        let range = Range::parse(range)?;
        if !range.contains(address) {
            return Err("shared formula master lies outside its declared range".into());
        }
        let (input, expr) = checked_formula(formula_text(node)?)?;
        if formula::can_spill(&expr) {
            return Err("dynamic arrays cannot use an XLSX shared formula record".into());
        }
        Ok(Self {
            anchor: address,
            range,
            input,
        })
    }

    fn expand(&self, address: Address, has_range: bool, text: &str) -> Result<String, String> {
        if !self.range.contains(address) {
            return Err("shared formula slave lies outside its declared range".into());
        }
        if address == self.anchor && has_range {
            return Ok(self.input.clone());
        }
        if has_range || !text.is_empty() {
            return Err("ambiguous XLSX shared formula slave".into());
        }
        let rows = address.row() as i32 - self.anchor.row() as i32;
        let cols = address.col() as i32 - self.anchor.col() as i32;
        formula::translate_references(&self.input, rows, cols)
    }
}

fn shared_id(node: Node<'_, '_>) -> Result<u32, String> {
    node.attribute("si")
        .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| "missing or invalid XLSX shared formula ID".into())
}

const MAX_NODES: u32 = 200_000;
const MAX_STORED_CELLS: usize = GRID_MAX_CELLS * 4;

pub(super) fn shared_strings(xml: &str, ns: &str) -> Result<Vec<String>, String> {
    let xml = parse_xml(xml, MAX_NODES)?;
    let root = xml.root_element();
    if !root.has_tag_name((ns, "sst")) {
        return Err("invalid XLSX shared string table".into());
    }
    let mut strings = Vec::new();
    for item in root.children().filter(Node::is_element) {
        if !item.has_tag_name((ns, "si")) || strings.len() == MAX_STORED_CELLS {
            return Err("invalid or excessive XLSX shared strings".into());
        }
        strings.push(rich_text(item, ns)?);
    }
    Ok(strings)
}

#[derive(Default)]
pub(super) struct Totals {
    input_bytes: usize,
    input_cells: usize,
    styled_cells: usize,
}

#[derive(Default)]
pub(super) struct ImportedSheet {
    pub(super) cells: BTreeMap<Address, String>,
    pub(super) sparklines: BTreeMap<Address, super::super::super::sparklines::Sparkline>,
    pub(super) styles: BTreeMap<Address, CellStyle>,
    pub(super) drawing: Option<String>,
    pub(super) tables: Vec<String>,
    pub(super) list_validation: Vec<super::super::super::validation::ListRule>,
    pub(super) highlight_rules: Vec<super::super::super::highlight::Rule>,
    pub(super) source_merges: bool,
    pub(super) range_filter: Option<super::super::super::filter::RangeFilter>,
    pub(super) outline: super::super::super::outline::Outline,
    pub(super) hidden_rows: std::collections::BTreeSet<u32>,
    pub(super) freeze_panes: super::super::super::freeze::FreezePanes,
    pub(super) freeze_import_warning: Option<super::super::super::freeze::FreezeImportWarning>,
}

pub(super) fn parse_sheet(
    xml: &str,
    (ns, sheet_name): (&str, &str),
    strings: &[String],
    styles: &Styles,
    totals: &mut Totals,
    (with_charts, with_tables): (bool, bool),
    validation: super::super::validation::ImportSite<'_>,
) -> Result<ImportedSheet, String> {
    let xml = parse_xml(xml, MAX_NODES)?;
    let root = xml.root_element();
    if !root.has_tag_name((ns, "worksheet")) {
        return Err("invalid worksheet XML".into());
    }
    let sparklines = super::super::sparklines::read(root, ns, sheet_name)?;
    let list_validation = super::super::validation::read(root, ns, validation)?;
    let highlight_rules = super::super::conditional::read_rules(root, ns, &styles.differential)?;
    let data = child(root, ns, "sheetData")?.ok_or("worksheet lacks sheetData")?;
    let source_merges = child(root, ns, "mergeCells")?
        .is_some_and(|merges| merges.children().any(|child| child.is_element()));
    let range_filter = super::super::filters::read(root, ns)?;
    if range_filter.is_some() && !with_tables && child(root, ns, "tableParts")?.is_some() {
        return Err("Cannot import a worksheet filter while omitting its table definitions".into());
    }
    let mut hidden_rows = std::collections::BTreeSet::new();
    let mut outline = super::super::super::outline::Outline::default();
    if let Some(properties) = child(root, ns, "sheetPr")?
        && let Some(settings) = child(properties, ns, "outlinePr")?
        && let Some(summary) = settings.attribute("summaryBelow")
    {
        outline.summary_below = Some(super::super::filters::flag(Some(summary))?);
    }
    let mut physical = BTreeMap::new();
    let mut next_row = 1;
    for row in data.children().filter(Node::is_element) {
        if !row.has_tag_name((ns, "row")) {
            return Err("unexpected entry in XLSX sheetData".into());
        }
        let row_number = row
            .attribute("r")
            .map(str::parse::<u32>)
            .transpose()
            .map_err(|_| "invalid XLSX row number")?
            .unwrap_or(next_row);
        if row_number < next_row || row_number > GRID_MAX_ROWS {
            return Err("out-of-order or unsupported XLSX row".into());
        }
        if super::super::filters::flag(row.attribute("hidden"))? {
            hidden_rows.insert(row_number);
        }
        let level = row
            .attribute("outlineLevel")
            .unwrap_or("0")
            .parse::<u8>()
            .map_err(|_| "Invalid XLSX worksheet row outline level")?;
        let collapsed = super::super::filters::flag(row.attribute("collapsed"))?;
        if level > 0 || collapsed {
            outline.rows.insert(
                row_number,
                super::super::super::outline::OutlineRow { level, collapsed },
            );
        }
        next_row = row_number + 1;
        let mut col = 0;
        for cell in row.children().filter(Node::is_element) {
            if !cell.has_tag_name((ns, "c")) || physical.len() == MAX_STORED_CELLS {
                return Err("invalid or excessive worksheet cells".into());
            }
            let address = match cell.attribute("r") {
                Some(reference) => Address::parse(reference)?,
                None if col < GRID_MAX_COLUMNS => Address::new(row_number - 1, col),
                None => return Err("too many columns in XLSX row".into()),
            };
            if address.row() != row_number - 1 || address.col() < col {
                return Err(format!(
                    "duplicate, unordered, or inconsistent XLSX cell {address}"
                ));
            }
            col = address.col() + 1;
            physical.insert(address, cell);
        }
    }

    let mut ignored = HashSet::new();
    let mut claimed = HashSet::new();
    let mut shared = BTreeMap::new();
    for (&address, &cell) in &physical {
        let Some(formula) = child(cell, ns, "f")? else {
            continue;
        };
        let kind = formula.attribute("t");
        if kind == Some("shared") {
            let id = shared_id(formula).map_err(|error| format!("cell {address}: {error}"))?;
            if let Some(reference) = formula.attribute("ref") {
                if shared.contains_key(&id) {
                    return Err(format!(
                        "cell {address}: duplicate XLSX shared formula master ID {id}"
                    ));
                }
                let master = SharedFormula::read(formula, address, reference)
                    .map_err(|error| format!("cell {address}: {error}"))?;
                shared.insert(id, master);
            }
        } else if kind == Some("array") {
            let text = formula_text(formula)?;
            let (_, expr) = checked_formula(text)?;
            let range_text = formula
                .attribute("ref")
                .ok_or("array formula missing its range")?;
            let first = range_text.split(':').next().unwrap_or(range_text);
            let range = Range::parse(range_text)?;
            let supported = formula::can_spill(&expr) || (range.area() == 1 && scalar_index(&expr));
            if !supported {
                return Err(format!("unsupported array formula at {address}"));
            }
            if range.start != address || Address::parse(first)? != address {
                return Err(format!("array range does not start at {address}"));
            }
            for addr in range.cells() {
                if claimed.len() == GRID_MAX_CELLS || !claimed.insert(addr) {
                    return Err("overlapping or excessive XLSX array ranges".into());
                }
                if addr != address {
                    ignored.insert(addr);
                }
            }
        }
    }

    let drawing = if with_charts {
        child(root, ns, "drawing")?
            .map(package::relationship_id)
            .transpose()?
            .map(str::to_owned)
    } else {
        None
    };
    let tables = if with_tables {
        super::tables::relationships(root, ns)?
    } else {
        Vec::new()
    };
    let (freeze_panes, freeze_import_warning) = super::super::panes::read(root, ns);
    let mut result = ImportedSheet {
        sparklines,
        range_filter,
        source_merges,
        hidden_rows,
        outline,
        freeze_panes,
        freeze_import_warning,
        drawing,
        tables,
        list_validation,
        highlight_rules,
        ..ImportedSheet::default()
    };
    for (address, node) in physical {
        if let Some(style) = styles
            .cell(node)
            .map_err(|error| format!("cell {address}: {error}"))?
        {
            totals.styled_cells += 1;
            if totals.styled_cells > GRID_MAX_STYLED_CELLS {
                return Err("XLSX exceeds the native styled cell limit".into());
            }
            result.styles.insert(address, style.clone());
        }
        let input = read_cell(
            node,
            ns,
            strings,
            ignored.contains(&address),
            &shared,
            address,
        )
        .map_err(|error| format!("cell {address}: {error}"))?;
        if let Some(input) = input {
            validate_input(&input).map_err(|error| format!("cell {address}: {error}"))?;
            totals.input_cells += 1;
            totals.input_bytes += input.len();
            if totals.input_cells > GRID_MAX_CELLS
                || totals.input_bytes > GRID_MAX_TOTAL_INPUT_BYTES
            {
                return Err(
                    "XLSX exceeds the native populated cell or grid input byte limit".into(),
                );
            }
            result.cells.insert(address, input);
        }
    }
    Ok(result)
}

// Some XLSX writers wrap a scalar INDEX in a singleton array record.
// A full row or column remains possible unless both indices are fixed and nonzero.
fn scalar_index(expr: &Expr) -> bool {
    fn nonzero_coordinate(expr: &Expr) -> bool {
        let number = match expr {
            Expr::Scalar(Scalar::Number(number)) => Some(*number),
            Expr::Scalar(Scalar::Text(text)) => text.trim().parse::<f64>().ok(),
            Expr::Unary(formula::Operator::Add | formula::Operator::Subtract, inner) => {
                return nonzero_coordinate(inner);
            }
            _ => None,
        };
        number.is_some_and(|number| number.is_finite() && number.abs() >= 1.0)
    }

    matches!(expr, Expr::Call(name, args) if name == "INDEX"
        && matches!(args.as_slice(), [_, row, column]
            if nonzero_coordinate(row) && nonzero_coordinate(column)))
}

fn read_cell(
    node: Node<'_, '_>,
    ns: &str,
    strings: &[String],
    spill: bool,
    shared: &BTreeMap<u32, SharedFormula>,
    address: Address,
) -> Result<Option<String>, String> {
    // Extension data may change the scalar meaning, so only consume recognized cell children.
    if node.children().filter(Node::is_element).any(|child| {
        !["f", "v", "is"]
            .into_iter()
            .any(|name| child.has_tag_name((ns, name)))
    }) {
        return Err("unsupported XLSX cell contents".into());
    }
    let formula = child(node, ns, "f")?;
    let value = child(node, ns, "v")?;
    let inline = child(node, ns, "is")?;
    let kind = node.attribute("t").unwrap_or("n");
    if spill {
        if formula.is_some() || inline.is_some() || kind != "n" {
            return Err("unexpected non-numeric data inside a dynamic array cache".into());
        }
        if let Some(value) = value {
            number(simple_text(value)?)?;
        }
        return Ok(None);
    }
    if let Some(formula) = formula {
        if inline.is_some() || !matches!(kind, "n" | "b" | "str" | "e" | "s") {
            return Err("unsupported cell type for an XLSX formula".into());
        }
        return match formula.attribute("t") {
            Some("shared") => {
                let id = shared_id(formula)?;
                let master = shared
                    .get(&id)
                    .ok_or_else(|| format!("missing XLSX shared formula master for ID {id}"))?;
                master
                    .expand(
                        address,
                        formula.attribute("ref").is_some(),
                        simple_text(formula)?,
                    )
                    .map(Some)
            }
            None | Some("normal" | "array") => {
                checked_formula(formula_text(formula)?).map(|(input, _)| Some(input))
            }
            _ => Err("unsupported XLSX data table or formula type".into()),
        };
    }
    let raw = value.map(simple_text).transpose()?;
    if kind == "inlineStr" {
        return match (inline, raw) {
            (Some(text), None) => rich_text(text, ns).map(literal_text).map(Some),
            _ => Err("invalid inline XLSX string cell".into()),
        };
    }
    if inline.is_some() {
        return Err("unexpected inline XLSX string".into());
    }
    match (kind, raw) {
        ("n", None | Some("")) => Ok(None),
        ("n", Some(raw)) => number(raw).map(|_| Some(raw.to_owned())),
        ("s", Some(raw)) => {
            let index = raw
                .parse::<usize>()
                .map_err(|_| "invalid shared string index")?;
            let value = strings
                .get(index)
                .ok_or("shared string index outside the XLSX table")?;
            Ok(Some(literal_text(value.clone())))
        }
        ("str", Some(raw)) => decode_string(raw).map(literal_text).map(Some),
        ("b", Some("1" | "true")) => Ok(Some("TRUE".into())),
        ("b", Some("0" | "false")) => Ok(Some("FALSE".into())),
        ("e", Some(error)) => {
            if !error.starts_with('#') || !matches!(formula::parse(error), Ok(Expr::Error(_))) {
                return Err(format!("unsupported XLSX error value {error:?}"));
            }
            Ok(Some(format!("={error}")))
        }
        _ => Err(format!("unsupported or invalid XLSX cell type {kind:?}")),
    }
}

fn simple_text<'a>(node: Node<'a, '_>) -> Result<&'a str, String> {
    if node.children().any(|child| !child.is_text()) {
        return Err("invalid nested markup in XLSX text".into());
    }
    Ok(node.text().unwrap_or_default())
}

fn formula_text<'a>(node: Node<'a, '_>) -> Result<&'a str, String> {
    let source = simple_text(node)?;
    if source.is_empty() || source.len() >= GRID_MAX_INPUT_BYTES {
        return Err("empty or oversized XLSX formula".into());
    }
    Ok(source)
}

fn number(raw: &str) -> Result<(), String> {
    if raw.trim().parse::<f64>().is_ok_and(f64::is_finite) {
        Ok(())
    } else {
        Err("invalid finite XLSX number".into())
    }
}

fn literal_text(mut text: String) -> String {
    if text.is_empty()
        || text.starts_with(['=', '\''])
        || !matches!(evaluate::literal(&text), Scalar::Text(_))
    {
        text.insert(0, '\'');
    }
    text
}

fn rich_text(node: Node<'_, '_>, ns: &str) -> Result<String, String> {
    let mut output = String::new();
    for part in node.children().filter(Node::is_element) {
        let t = if part.has_tag_name((ns, "t")) {
            part
        } else if part.has_tag_name((ns, "r")) {
            child(part, ns, "t")?.ok_or("XLSX rich text run lacks text")?
        } else if part.has_tag_name((ns, "rPh")) || part.has_tag_name((ns, "phoneticPr")) {
            continue;
        } else {
            return Err("unsupported XLSX string content".into());
        };
        output.push_str(&decode_string(simple_text(t)?)?);
        if output.len() > GRID_MAX_INPUT_BYTES {
            return Err("XLSX cell text exceeds the native UTF-8 byte limit".into());
        }
    }
    Ok(output)
}

pub(super) fn decode_string(text: &str) -> Result<String, String> {
    if text.len() > GRID_MAX_INPUT_BYTES * 7 {
        return Err("XLSX cell text exceeds the native UTF-8 byte limit".into());
    }
    let mut units = Vec::new();
    let mut remaining = text;
    while let Some(index) = remaining.find("_x") {
        units.extend(remaining[..index].encode_utf16());
        remaining = &remaining[index..];
        if let Some(digits) = remaining.get(2..6)
            && remaining.as_bytes().get(6) == Some(&b'_')
            && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            units.push(
                u16::from_str_radix(digits, 16).map_err(|_| "invalid XLSX character escape")?,
            );
            remaining = &remaining[7..];
        } else {
            units.push(u16::from(b'_'));
            remaining = &remaining[1..];
        }
    }
    units.extend(remaining.encode_utf16());
    String::from_utf16(&units).map_err(|_| "invalid XLSX UTF-16 character escape".into())
}

fn checked_formula(text: &str) -> Result<(String, Expr), String> {
    let input = translate_formula(text)?;
    if input.len() > GRID_MAX_INPUT_BYTES {
        return Err("translated XLSX formula exceeds the native cell input limit".into());
    }
    let expr = formula::parse(&input[1..])?;
    validate_functions(&expr)?;
    Ok((input, expr))
}

fn validate_functions(expr: &Expr) -> Result<(), String> {
    match expr {
        Expr::Call(name, args) => {
            if !matches!(
                name.as_str(),
                "XLOOKUP"
                    | "INDEX"
                    | "MATCH"
                    | "COUNTIF"
                    | "COUNTIFS"
                    | "SUMIF"
                    | "SUMIFS"
                    | "SUMPRODUCT"
                    | "SUBTOTAL"
                    | "ISBLANK"
                    | "SUM"
                    | "AVERAGE"
                    | "MIN"
                    | "MAX"
                    | "COUNT"
                    | "SEQUENCE"
                    | "IF"
                    | "IFERROR"
            ) {
                return Err(format!("unsupported XLSX formula function {name:?}"));
            }
            args.iter().try_for_each(validate_functions)
        }
        Expr::Binary(_, left, right) => {
            validate_functions(left)?;
            validate_functions(right)
        }
        Expr::Unary(_, inner) | Expr::Qualified(_, inner) => validate_functions(inner),
        _ => Ok(()),
    }
}

fn is_sequence(text: &str) -> bool {
    ["_xlfn.SEQUENCE", "SEQUENCE"]
        .into_iter()
        .any(|name| prefix_eq(text, name).is_some_and(|rest| rest.trim_start().starts_with('(')))
}

fn prefix_eq<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .filter(|part| part.eq_ignore_ascii_case(prefix))?;
    text.get(prefix.len()..)
}

fn quoted_end(text: &str, quote: char) -> Result<usize, String> {
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, ch)) = chars.next() {
        if ch == quote {
            if chars.peek().is_some_and(|&(_, next)| next == quote) {
                chars.next();
            } else {
                return Ok(index + 1);
            }
        }
    }
    Err("unclosed quote in XLSX formula".into())
}

fn anchor(text: &str) -> Result<(&str, &str), String> {
    let text = text
        .trim_start()
        .strip_prefix('(')
        .ok_or("invalid XLSX ANCHORARRAY")?;
    let mut suffix = text.trim_start();
    if suffix.starts_with('\'') {
        suffix = &suffix[quoted_end(suffix, '\'')?..];
    }
    let end = suffix.find(')').ok_or("unclosed XLSX ANCHORARRAY")?;
    let argument = text[..text.len() - suffix.len() + end].trim();
    let reference = argument
        .rsplit_once('!')
        .map_or(argument, |(_, reference)| reference);
    Address::parse(reference).map_err(|_| "invalid XLSX ANCHORARRAY reference")?;
    Ok((argument, &suffix[end + 1..]))
}

pub(super) fn translate_formula(mut text: &str) -> Result<String, String> {
    let mut result = String::from("=");
    let mut token_start = true;
    while let Some(ch) = text.chars().next() {
        if matches!(ch, '\'' | '"') {
            let end = quoted_end(text, ch)?;
            result.push_str(&text[..end]);
            text = &text[end..];
            token_start = true;
        } else if token_start && let Some(rest) = prefix_eq(text, "_xlfn.ANCHORARRAY") {
            let (reference, suffix) = anchor(rest)?;
            result.push_str(reference);
            result.push('#');
            text = suffix;
            token_start = false;
        } else if token_start
            && let Some(rest) = prefix_eq(text, "_xlfn.XLOOKUP")
            && rest.trim_start().starts_with('(')
        {
            result.push_str("XLOOKUP");
            text = rest;
            token_start = false;
        } else if token_start
            && is_sequence(text)
            && let Some(rest) = prefix_eq(text, "_xlfn.SEQUENCE")
        {
            result.push_str("SEQUENCE");
            text = rest;
            token_start = false;
        } else {
            result.push(ch);
            text = &text[ch.len_utf8()..];
            token_start = !(ch.is_alphanumeric() || matches!(ch, '_' | '.'));
        }
    }
    Ok(result)
}
