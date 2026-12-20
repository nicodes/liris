use std::{collections::BTreeMap, fmt::Write as FmtWrite, io::Read, ops::Range, sync::Arc};

use flate2::read::ZlibDecoder;

use super::PDF_IMPORT_MAX_BYTES;

pub(super) const MAX_OBJECTS: usize = 4096;
const MAX_TOKENS: usize = 350_000;
const MAX_DEPTH: usize = 32;
const MAX_MEMBERS: usize = 16_384;
const MAX_NUMBER: f64 = 1e12;

pub(super) type Dict = BTreeMap<Vec<u8>, Value>;

#[derive(Clone, Debug)]
pub(super) enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Name(Vec<u8>),
    String(Vec<u8>),
    Array(Vec<Value>),
    Dict(Dict),
    Ref(usize),
}

impl Value {
    pub(super) fn number(&self) -> Option<f64> {
        if let Self::Num(value) = self {
            Some(*value)
        } else {
            None
        }
    }
    pub(super) fn integer(&self) -> Option<usize> {
        let value = self.number()?;
        (value >= 0.0 && value.fract() == 0.0 && value <= usize::MAX as f64)
            .then_some(value as usize)
    }
    pub(super) fn dict(&self) -> Option<&Dict> {
        if let Self::Dict(value) = self {
            Some(value)
        } else {
            None
        }
    }
    pub(super) fn name(&self) -> Option<&[u8]> {
        if let Self::Name(value) = self {
            Some(value)
        } else {
            None
        }
    }
    pub(super) fn string(&self) -> Option<&[u8]> {
        if let Self::String(value) = self {
            Some(value)
        } else {
            None
        }
    }
    pub(super) fn array(&self) -> Option<&[Value]> {
        if let Self::Array(value) = self {
            Some(value)
        } else {
            None
        }
    }
    pub(super) fn reference(&self) -> Option<usize> {
        if let Self::Ref(value) = self {
            Some(*value)
        } else {
            None
        }
    }

    pub(super) fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(value) => write!(out, "{value}").unwrap(),
            Self::Num(value) => write!(out, "{value}").unwrap(),
            Self::Name(name) => write_name(out, name),
            Self::String(bytes) => write_hex(out, bytes),
            Self::Array(items) => {
                out.push('[');
                for item in items {
                    item.write(out);
                    out.push(' ');
                }
                out.push(']');
            }
            Self::Dict(items) => {
                out.push_str("<<");
                for (key, item) in items {
                    out.push(' ');
                    write_name(out, key);
                    out.push(' ');
                    item.write(out);
                }
                out.push_str(" >>");
            }
            Self::Ref(value) => write!(out, "{value} 0 R").unwrap(),
        }
    }
}

pub(super) fn get<'a>(dict: &'a Dict, name: &[u8]) -> Option<&'a Value> {
    dict.get(name)
}

fn write_name(out: &mut String, bytes: &[u8]) {
    out.push('/');
    for byte in bytes {
        if (33..=126).contains(byte) && !delimiter(*byte) && *byte != b'#' {
            out.push(char::from(*byte));
        } else {
            write!(out, "#{byte:02X}").unwrap();
        }
    }
}

pub(super) fn write_hex(out: &mut String, bytes: &[u8]) {
    out.push('<');
    for byte in bytes {
        write!(out, "{byte:02X}").unwrap();
    }
    out.push('>');
}

#[derive(Debug)]
pub(super) struct Object {
    pub(super) value: Value,
    pub(super) body: Range<usize>,
    pub(super) stream: Option<Range<usize>>,
    extent: Range<usize>,
}

#[derive(Debug)]
pub(super) struct File {
    pub(super) bytes: Arc<[u8]>,
    pub(super) objects: BTreeMap<usize, Object>,
    pub(super) root: usize,
}

impl File {
    pub(super) fn read(bytes: Arc<[u8]>) -> Result<Self, String> {
        Self::read_with_policy(bytes, false)
    }

    /// Illustrator-compatible artwork may contain passive metadata and
    /// packaged editing data. Draw ignores those objects and never decodes them.
    pub(super) fn read_illustration(bytes: Arc<[u8]>) -> Result<Self, String> {
        Self::read_with_policy(bytes, true)
    }

    fn read_with_policy(bytes: Arc<[u8]>, allow_passive_objects: bool) -> Result<Self, String> {
        if bytes.len() > PDF_IMPORT_MAX_BYTES {
            return Err(format!("PDF exceeds {PDF_IMPORT_MAX_BYTES} bytes"));
        }
        if !bytes.starts_with(b"%PDF-1.") || !matches!(bytes.get(7), Some(b'0'..=b'7')) {
            return Err("expected a supported PDF 1.0–1.7 header".into());
        }
        let tail = bytes.len().saturating_sub(4096);
        let startxref = bytes[tail..]
            .windows(9)
            .rposition(|word| word == b"startxref")
            .ok_or("PDF has no final startxref")?
            + tail;
        let mut tail_cursor = Cursor::at(&bytes, startxref + 9);
        let xref = tail_cursor.integer()?;
        let eof = tail_cursor.pos;
        let end = bytes[eof..]
            .iter()
            .position(|byte| !space(*byte))
            .map(|i| i + eof)
            .ok_or("PDF has no final EOF marker")?;
        if !bytes[end..].starts_with(b"%%EOF")
            || bytes[end + 5..].iter().any(|byte| !space(*byte))
            || xref >= startxref
        {
            return Err("invalid PDF end-of-file or cross-reference offset".into());
        }

        let mut cursor = Cursor::at(&bytes, xref);
        if cursor.word()? != b"xref" {
            return Err("PDF import requires a classic cross-reference table".into());
        }
        let mut entries = BTreeMap::new();
        loop {
            if cursor.accept(b"trailer")? {
                break;
            }
            let start = cursor.integer()?;
            let count = cursor.integer()?;
            let end = start
                .checked_add(count)
                .filter(|end| *end <= MAX_OBJECTS + 1)
                .ok_or("PDF cross-reference table exceeds the object limit")?;
            for id in start..end {
                let offset = cursor.integer()?;
                let generation = cursor.integer()?;
                let mode = cursor.word()?;
                let entry = match mode {
                    b"f" => None,
                    b"n" if id > 0 && generation == 0 && offset < xref => Some(offset),
                    _ => {
                        return Err(
                            "unsupported PDF object generation or cross-reference entry".into()
                        );
                    }
                };
                if entries.insert(id, entry).is_some() {
                    return Err("PDF cross-reference contains duplicate entries".into());
                }
            }
        }
        let mut budgets = MAX_TOKENS;
        let trailer = cursor.value(&mut budgets)?;
        let trailer = trailer
            .dict()
            .ok_or("invalid PDF cross-reference trailer")?;
        for key in [b"Encrypt".as_slice(), b"Prev", b"XRefStm"] {
            if get(trailer, key).is_some() {
                return Err("encrypted PDFs, incremental sections and hybrid cross-references are unsupported".into());
            }
        }
        let declared = get(trailer, b"Size")
            .and_then(Value::integer)
            .ok_or("PDF trailer has no valid object count")?;
        if declared > MAX_OBJECTS + 1
            || entries
                .last_key_value()
                .is_some_and(|(id, _)| *id >= declared)
        {
            return Err("invalid PDF trailer object count".into());
        }
        let root = get(trailer, b"Root")
            .and_then(Value::reference)
            .ok_or("PDF trailer has no catalog reference")?;
        let mut objects = BTreeMap::new();
        for (&id, offset) in &entries {
            let Some(offset) = offset else { continue };
            let object = read_object(&bytes[..xref], id, *offset, &entries, &mut budgets)?;
            objects.insert(id, object);
        }
        let mut extents = objects
            .values()
            .map(|object| &object.extent)
            .collect::<Vec<_>>();
        extents.sort_by_key(|extent| extent.start);
        if extents.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return Err("PDF cross-reference points inside another object".into());
        }
        for object in objects.values() {
            validate(&object.value, &objects, allow_passive_objects)?;
            if object.stream.is_some() {
                let dict = object.value.dict().expect("validated stream dictionary");
                if [b"F".as_slice(), b"FFilter", b"FDecodeParms"]
                    .into_iter()
                    .any(|key| get(dict, key).is_some())
                {
                    return Err("external PDF streams are unsupported".into());
                }
            }
        }
        let file = Self {
            bytes,
            objects,
            root,
        };
        if file
            .dict(root)?
            .get(b"Type".as_slice())
            .and_then(Value::name)
            != Some(b"Catalog")
        {
            return Err("PDF root must be a catalog".into());
        }
        Ok(file)
    }

    pub(super) fn object(&self, id: usize) -> Result<&Object, String> {
        self.objects
            .get(&id)
            .ok_or_else(|| format!("PDF object {id} is missing"))
    }

    pub(super) fn dict(&self, id: usize) -> Result<&Dict, String> {
        self.object(id)?
            .value
            .dict()
            .ok_or_else(|| format!("PDF object {id} must be a dictionary"))
    }

    pub(super) fn resolve<'a>(&'a self, mut value: &'a Value) -> Result<&'a Value, String> {
        for _ in 0..MAX_DEPTH {
            if let Value::Ref(id) = value {
                value = &self.object(*id)?.value;
            } else {
                return Ok(value);
            }
        }
        Err("PDF object reference chain is too deep".into())
    }

    pub(super) fn stream(&self, id: usize, remaining: usize) -> Result<Vec<u8>, String> {
        let object = self.object(id)?;
        let range = object
            .stream
            .clone()
            .ok_or_else(|| format!("PDF object {id} is not a stream"))?;
        let dict = object.value.dict().expect("validated stream dictionary");
        let data = &self.bytes[range];
        let Some(filter) = get(dict, b"Filter") else {
            return if data.len() <= remaining {
                Ok(data.to_vec())
            } else {
                Err("PDF decoded stream budget exceeded".into())
            };
        };
        if get(dict, b"DecodeParms").is_some_and(|value| !matches!(value, Value::Null)) {
            return Err("PDF stream decode parameters are outside the preview subset".into());
        }
        let filter = self.resolve(filter)?;
        let filter = match filter {
            Value::Array(items) if items.len() == 1 => self.resolve(&items[0])?,
            other => other,
        };
        if !matches!(filter.name(), Some(b"FlateDecode" | b"Fl")) {
            return Err("PDF stream filter is outside the preview subset".into());
        }
        let mut decoded = Vec::new();
        ZlibDecoder::new(data)
            .take(remaining as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|error| format!("invalid Flate PDF stream: {error}"))?;
        if decoded.len() > remaining {
            return Err("PDF decoded stream budget exceeded".into());
        }
        Ok(decoded)
    }
}

fn read_object(
    bytes: &[u8],
    id: usize,
    offset: usize,
    entries: &BTreeMap<usize, Option<usize>>,
    budget: &mut usize,
) -> Result<Object, String> {
    let mut cursor = Cursor::at(bytes, offset);
    if cursor.integer()? != id || cursor.integer()? != 0 || cursor.word()? != b"obj" {
        return Err(format!("cross-reference does not point to PDF object {id}"));
    }
    cursor.skip();
    let begin = cursor.pos;
    let value = cursor.value(budget)?;
    let stream = if cursor.accept(b"stream")? {
        let dict = value.dict().ok_or("PDF stream requires a dictionary")?;
        let length = get(dict, b"Length").ok_or("PDF stream has no length")?;
        let length = if let Value::Ref(reference) = length {
            let offset = entries
                .get(reference)
                .copied()
                .flatten()
                .ok_or("missing PDF stream length record")?;
            let mut indirect = Cursor::at(bytes, offset);
            if indirect.integer()? != *reference
                || indirect.integer()? != 0
                || indirect.word()? != b"obj"
            {
                return Err("invalid PDF stream length record".into());
            }
            let length = indirect.integer()?;
            if indirect.word()? != b"endobj" {
                return Err("invalid PDF stream length record".into());
            }
            length
        } else {
            length.integer().ok_or("invalid PDF stream length")?
        };
        match cursor.bytes.get(cursor.pos..) {
            Some(rest) if rest.starts_with(b"\r\n") => cursor.pos += 2,
            Some(rest) if rest.starts_with(b"\n") || rest.starts_with(b"\r") => cursor.pos += 1,
            _ => return Err("PDF stream keyword must end its line".into()),
        }
        let start = cursor.pos;
        cursor.pos = start
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or("PDF stream extends beyond its cross-reference table")?;
        let end = cursor.pos;
        if cursor.word()? != b"endstream" {
            return Err("PDF stream length does not match its terminator".into());
        }
        Some(start..end)
    } else {
        None
    };
    cursor.skip();
    let end = cursor.pos;
    if cursor.word()? != b"endobj" {
        return Err(format!("PDF object {id} has no endobj marker"));
    }
    Ok(Object {
        value,
        body: begin..end,
        stream,
        extent: offset..cursor.pos,
    })
}

fn validate(
    value: &Value,
    objects: &BTreeMap<usize, Object>,
    allow_passive_objects: bool,
) -> Result<(), String> {
    let forbidden = |name: &[u8]| {
        if allow_passive_objects
            && matches!(
                name,
                b"Metadata" | b"EmbeddedFiles" | b"EmbeddedFile" | b"Filespec" | b"FileSpec"
            )
        {
            return false;
        }
        matches!(
            name,
            b"Encrypt"
                | b"JavaScript"
                | b"JS"
                | b"AA"
                | b"OpenAction"
                | b"Launch"
                | b"EmbeddedFiles"
                | b"EmbeddedFile"
                | b"Filespec"
                | b"FileSpec"
                | b"FileAttachment"
                | b"Ref"
                | b"RichMedia"
                | b"Movie"
                | b"Sound"
                | b"Rendition"
                | b"SubmitForm"
                | b"ImportData"
                | b"ResetForm"
                | b"GoToR"
                | b"GoToE"
                | b"URI"
                | b"XFA"
                | b"3D"
                | b"Action"
                | b"ObjStm"
                | b"XRef"
                | b"Crypt"
                | b"PS"
                | b"Collection"
                | b"Metadata"
        )
    };
    match value {
        Value::Dict(dict) => {
            for (key, item) in dict {
                if forbidden(key) {
                    return Err(format!(
                        "unsupported PDF feature /{}",
                        String::from_utf8_lossy(key)
                    ));
                }
                validate(item, objects, allow_passive_objects)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                validate(item, objects, allow_passive_objects)?;
            }
        }
        Value::Name(name) if forbidden(name) => {
            return Err(format!(
                "unsupported PDF feature /{}",
                String::from_utf8_lossy(name)
            ));
        }
        Value::Ref(id) if !objects.contains_key(id) => {
            return Err(format!("PDF reference {id} is missing"));
        }
        _ => {}
    }
    Ok(())
}

pub(super) struct Cursor<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) pos: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn at(bytes: &'a [u8], pos: usize) -> Self {
        Self { bytes, pos }
    }

    fn skip(&mut self) {
        loop {
            while self.bytes.get(self.pos).is_some_and(|byte| space(*byte)) {
                self.pos += 1;
            }
            if self.bytes.get(self.pos) != Some(&b'%') {
                break;
            }
            while self
                .bytes
                .get(self.pos)
                .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
            {
                self.pos += 1;
            }
        }
    }

    pub(super) fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.bytes.get(self.pos).copied()
    }

    pub(super) fn word(&mut self) -> Result<&'a [u8], String> {
        self.skip();
        let start = self.pos;
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|byte| !space(*byte) && !delimiter(*byte))
        {
            self.pos += 1;
        }
        if start == self.pos {
            return Err(format!("expected PDF token at byte {}", self.pos));
        }
        Ok(&self.bytes[start..self.pos])
    }

    fn accept(&mut self, target: &[u8]) -> Result<bool, String> {
        self.skip();
        let start = self.pos;
        let Some(byte) = self.bytes.get(start) else {
            return Ok(false);
        };
        if space(*byte) || delimiter(*byte) {
            return Ok(false);
        }
        if self.word()? == target {
            return Ok(true);
        }
        self.pos = start;
        Ok(false)
    }

    fn integer(&mut self) -> Result<usize, String> {
        integer(self.word()?)
            .ok_or_else(|| format!("expected PDF nonnegative integer at byte {}", self.pos))
    }

    pub(super) fn value(&mut self, budget: &mut usize) -> Result<Value, String> {
        self.value_at(budget, 0)
    }

    fn value_at(&mut self, budget: &mut usize, depth: usize) -> Result<Value, String> {
        if *budget == 0 || depth == MAX_DEPTH {
            return Err("PDF object complexity limit exceeded".into());
        }
        *budget -= 1;
        match self.peek().ok_or("unexpected end of PDF data")? {
            b'/' => self.name().map(Value::Name),
            b'(' => self.literal().map(Value::String),
            b'<' if self.bytes.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                let mut items = BTreeMap::new();
                loop {
                    if self.peek() == Some(b'>') && self.bytes.get(self.pos + 1) == Some(&b'>') {
                        self.pos += 2;
                        return Ok(Value::Dict(items));
                    }
                    if items.len() >= MAX_MEMBERS || self.peek() != Some(b'/') {
                        return Err("invalid or oversized PDF dictionary".into());
                    }
                    let key = self.name()?;
                    let item = self.value_at(budget, depth + 1)?;
                    if items.insert(key, item).is_some() {
                        return Err("PDF dictionary contains duplicate keys".into());
                    }
                }
            }
            b'<' => self.hex_string().map(Value::String),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                while self.peek() != Some(b']') {
                    if items.len() >= MAX_MEMBERS {
                        return Err("PDF array exceeds its item limit".into());
                    }
                    items.push(self.value_at(budget, depth + 1)?);
                }
                self.pos += 1;
                Ok(Value::Array(items))
            }
            _ => {
                let word = self.word()?;
                match word {
                    b"null" => Ok(Value::Null),
                    b"true" => Ok(Value::Bool(true)),
                    b"false" => Ok(Value::Bool(false)),
                    _ => {
                        let original = self.pos;
                        let number = pdf_number(word)?;
                        if let Some(id) = integer(word) {
                            let generation = self.word().ok().and_then(integer);
                            if let Some(generation) = generation
                                && self.accept(b"R")?
                            {
                                return if generation == 0 && (1..=MAX_OBJECTS).contains(&id) {
                                    Ok(Value::Ref(id))
                                } else {
                                    Err("unsupported PDF object reference".into())
                                };
                            }
                            self.pos = original;
                        }
                        Ok(Value::Num(number))
                    }
                }
            }
        }
    }

    fn name(&mut self) -> Result<Vec<u8>, String> {
        self.pos += 1;
        let mut name = Vec::new();
        while let Some(byte) = self.bytes.get(self.pos).copied() {
            if space(byte) || delimiter(byte) {
                break;
            }
            self.pos += 1;
            let value = if byte == b'#' {
                let pair = self
                    .bytes
                    .get(self.pos..self.pos + 2)
                    .ok_or("truncated PDF name escape")?;
                self.pos += 2;
                hex(pair[0])
                    .zip(hex(pair[1]))
                    .map(|(a, b)| (a << 4) | b)
                    .ok_or("invalid PDF name escape")?
            } else {
                byte
            };
            if value == 0 || name.len() == 128 {
                return Err("invalid or oversized PDF name".into());
            }
            name.push(value);
        }
        Ok(name)
    }

    fn literal(&mut self) -> Result<Vec<u8>, String> {
        self.pos += 1;
        let mut depth = 1usize;
        let mut data = Vec::new();
        while let Some(byte) = self.bytes.get(self.pos).copied() {
            self.pos += 1;
            let value = match byte {
                b'(' => {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err("PDF string nesting exceeds its limit".into());
                    }
                    b'('
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(data);
                    }
                    b')'
                }
                b'\r' => {
                    if self.bytes.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    b'\n'
                }
                b'\\' => {
                    let escape = *self
                        .bytes
                        .get(self.pos)
                        .ok_or("truncated PDF string escape")?;
                    self.pos += 1;
                    match escape {
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'b' => 8,
                        b'f' => 12,
                        b'\r' | b'\n' => {
                            if escape == b'\r' && self.bytes.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                            continue;
                        }
                        b'0'..=b'7' => {
                            let mut result = escape - b'0';
                            for _ in 0..2 {
                                let Some(next @ b'0'..=b'7') = self.bytes.get(self.pos).copied()
                                else {
                                    break;
                                };
                                result = result.wrapping_mul(8).wrapping_add(next - b'0');
                                self.pos += 1;
                            }
                            result
                        }
                        other => other,
                    }
                }
                other => other,
            };
            data.push(value);
        }
        Err("PDF literal string has no closing parenthesis".into())
    }

    fn hex_string(&mut self) -> Result<Vec<u8>, String> {
        self.pos += 1;
        self.inline_hex()
    }

    pub(super) fn inline_hex(&mut self) -> Result<Vec<u8>, String> {
        let mut upper = None;
        let mut data = Vec::new();
        while let Some(byte) = self.bytes.get(self.pos).copied() {
            self.pos += 1;
            if byte == b'>' {
                if let Some(first) = upper {
                    data.push(first << 4);
                }
                return Ok(data);
            }
            if space(byte) {
                continue;
            }
            let digit = hex(byte).ok_or("invalid PDF hex string")?;
            if let Some(first) = upper.take() {
                data.push(first << 4 | digit);
            } else {
                upper = Some(digit);
            }
        }
        Err("PDF hex string has no terminator".into())
    }
}

pub(super) fn pdf_number(word: &[u8]) -> Result<f64, String> {
    if word.len() > 32
        || !word
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.'))
    {
        return Err("expected a bounded PDF decimal number".into());
    }
    std::str::from_utf8(word)
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.abs() <= MAX_NUMBER)
        .ok_or_else(|| "invalid PDF decimal number".into())
}

fn integer(word: &[u8]) -> Option<usize> {
    if word.is_empty() || !word.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(word).ok()?.parse().ok()
}

fn space(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 12 | b'\r' | b' ')
}
fn delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}
fn hex(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|value| value as u8)
}
