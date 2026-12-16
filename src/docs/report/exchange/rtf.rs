use std::{collections::BTreeMap, fmt::Write as _};

use super::{
    Docs,
    import::{ImportedParagraph, ImportedReport},
};
use crate::docs::{Marks, ParagraphStyle, SOFT_LINE_BREAK, TXT_IMPORT_MAX_BYTES};

const MAX_RTF_GROUPS: usize = 64;

#[derive(Clone, Copy, Debug)]
struct State {
    marks: Marks,
    unicode_skip: usize,
    skip_unknown_destination: bool,
    ignored: bool,
    reading_styles: bool,
    style_id: Option<i32>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            marks: Marks::default(),
            unicode_skip: 1,
            skip_unknown_destination: false,
            ignored: false,
            reading_styles: false,
            style_id: None,
        }
    }
}

pub(super) fn read(bytes: &[u8]) -> Result<Docs, String> {
    if bytes.len() > crate::docs::DOCX_IMPORT_MAX_BYTES {
        return Err("RTF exceeds 16 MiB".into());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let bytes = trim_ascii(bytes);
    if !bytes.starts_with(b"{\\rtf1") {
        return Err("invalid RTF 1 document header".into());
    }
    let mut report = Reader {
        nesting: Vec::new(),
        state: State::default(),
        report: ImportedReport::new(Default::default()),
        paragraph: ImportedParagraph::default(),
        fallback: 0,
        units: String::new(),
        high: None,
        bytes: 0,
        closed: false,
        styles: BTreeMap::from([(0, ParagraphStyle::Normal)]),
        style_text: String::new(),
    };
    let mut position = 0;
    while let Some(&byte) = bytes.get(position) {
        if report.closed {
            if !byte.is_ascii_whitespace() {
                return Err("unexpected data after RTF document".into());
            }
            position += 1;
            continue;
        }
        position += 1;
        match byte {
            b'{' => {
                if report.nesting.len() == MAX_RTF_GROUPS {
                    return Err("RTF group limit exceeded".into());
                }
                report.drain()?;
                report.nesting.push(report.state);
            }
            b'}' => {
                report.drain()?;
                report.state = report.nesting.pop().ok_or("unbalanced RTF groups")?;
                report.closed = report.nesting.is_empty();
            }
            b'\\' => {
                let start = position;
                let control = bytes
                    .get(position)
                    .copied()
                    .ok_or("truncated RTF control")?;
                position += 1;
                if control.is_ascii_alphabetic() {
                    while bytes.get(position).is_some_and(u8::is_ascii_alphabetic) {
                        position += 1;
                    }
                    if position - start > 64 {
                        return Err("oversized RTF control name".into());
                    }
                    let word =
                        std::str::from_utf8(&bytes[start..position]).expect("ASCII RTF control");
                    let start = position;
                    if bytes.get(position) == Some(&b'-') {
                        position += 1;
                    }
                    while bytes.get(position).is_some_and(u8::is_ascii_digit) {
                        position += 1;
                    }
                    let argument = if start != position {
                        Some(
                            std::str::from_utf8(&bytes[start..position])
                                .expect("ASCII RTF number")
                                .parse::<i32>()
                                .map_err(|_| "invalid RTF numeric control")?,
                        )
                    } else {
                        None
                    };
                    if bytes.get(position) == Some(&b' ') {
                        position += 1;
                    }
                    report.control(word, argument)?;
                } else {
                    let ch = match control {
                        b'*' => {
                            report.state.skip_unknown_destination = true;
                            None
                        }
                        b'\'' => {
                            let encoded = bytes
                                .get(position..position + 2)
                                .ok_or("truncated RTF hexadecimal text")?;
                            position += 2;
                            let value =
                                std::str::from_utf8(encoded).map_err(|_| "invalid RTF hex text")?;
                            Some(windows(
                                u8::from_str_radix(value, 16)
                                    .map_err(|_| "invalid RTF hexadecimal text")?,
                            ))
                        }
                        b'{' | b'}' | b'\\' => Some(char::from(control)),
                        b'~' => Some('\u{a0}'),
                        b'_' => Some('\u{2011}'),
                        b'-' => Some('\u{ad}'),
                        b'\r' | b'\n' => None,
                        _ => return Err("unsupported RTF control symbol".into()),
                    };
                    if let Some(ch) = ch {
                        report.character(ch)?;
                    }
                }
            }
            b'\r' | b'\n' => (),
            byte => report.character(windows(byte))?,
        }
    }
    if !report.closed {
        return Err("unterminated RTF document".into());
    }
    if report.high.is_some() {
        return Err("incomplete RTF Unicode surrogate".into());
    }
    if !report.paragraph.text.is_empty()
        || report.report.previous().is_none()
        || report.paragraph.page_break
    {
        report.report.paragraph(report.paragraph)?;
    }
    report.report.finish(false)
}

struct Reader {
    nesting: Vec<State>,
    state: State,
    report: ImportedReport,
    paragraph: ImportedParagraph,
    fallback: usize,
    units: String,
    high: Option<u16>,
    bytes: usize,
    closed: bool,
    styles: BTreeMap<i32, ParagraphStyle>,
    style_text: String,
}

impl Reader {
    fn control(&mut self, word: &str, argument: Option<i32>) -> Result<(), String> {
        if matches!(
            word,
            "bin"
                | "object"
                | "objdata"
                | "pict"
                | "datastore"
                | "filetbl"
                | "do"
                | "field"
                | "fldinst"
                | "formfield"
                | "annotation"
                | "nonshppict"
        ) {
            return Err(format!("unsupported RTF object or field \\{word}"));
        }
        if self.state.skip_unknown_destination {
            if !matches!(
                word,
                "generator" | "latentstyles" | "listtable" | "listoverridetable"
            ) {
                return Err(format!("unsupported RTF destination \\{word}"));
            }
            self.state.skip_unknown_destination = false;
            self.state.ignored = true;
        }
        if self.state.ignored {
            if self.state.reading_styles && word == "s" {
                self.state.style_id = argument;
                self.style_text.clear();
            }
            return Ok(());
        }
        if matches!(word, "fonttbl" | "colortbl" | "stylesheet" | "info") {
            self.drain()?;
            self.state.ignored = true;
            self.state.reading_styles = word == "stylesheet";
            return Ok(());
        }
        let on = Some(argument != Some(0));
        match word {
            "u" => {
                self.fallback = self.state.unicode_skip;
                let unit = argument
                    .filter(|value| (-32768..=65535).contains(value))
                    .ok_or("invalid RTF Unicode code unit")? as u16;
                if (0xd800..=0xdbff).contains(&unit) {
                    if self.high.replace(unit).is_some() {
                        return Err("invalid RTF Unicode surrogate pair".into());
                    }
                } else if (0xdc00..=0xdfff).contains(&unit) {
                    let high = self.high.take().ok_or("isolated RTF low surrogate")?;
                    let code =
                        0x10000 + (u32::from(high) - 0xd800) * 1024 + u32::from(unit) - 0xdc00;
                    self.units
                        .push(char::from_u32(code).ok_or("invalid RTF Unicode scalar")?);
                } else {
                    if self.high.is_some() {
                        return Err("isolated RTF high surrogate".into());
                    }
                    self.units
                        .push(char::from_u32(u32::from(unit)).ok_or("invalid RTF Unicode scalar")?);
                }
                if self.units.len() >= 4096 {
                    self.drain()?;
                }
            }
            "uc" => {
                self.state.unicode_skip = argument
                    .filter(|value| (0..=8).contains(value))
                    .ok_or("unsupported RTF fallback length")?
                    as usize
            }
            "b" => {
                self.drain()?;
                self.state.marks.bold = on;
            }
            "i" => {
                self.drain()?;
                self.state.marks.italic = on;
            }
            "ul" => {
                self.drain()?;
                self.state.marks.underline = on;
            }
            "ulnone" => {
                self.drain()?;
                self.state.marks.underline = Some(false);
            }
            "strike" => {
                self.drain()?;
                self.state.marks.strike = on;
            }
            "plain" => {
                self.drain()?;
                self.state.marks = Marks::default();
            }
            "pard" => {
                self.drain()?;
                self.paragraph.style = ParagraphStyle::Normal;
            }
            "s" => {
                self.drain()?;
                let id = argument.ok_or("invalid RTF paragraph style code")?;
                self.paragraph.style = *self
                    .styles
                    .get(&id)
                    .ok_or("unsupported RTF paragraph style")?;
            }
            "par" | "page" => {
                self.drain()?;
                self.paragraph.page_break = word == "page";
                self.report.paragraph(std::mem::take(&mut self.paragraph))?;
            }
            "line" => self.character(SOFT_LINE_BREAK)?,
            "tab" => self.character('\t')?,
            "emdash" => self.character('—')?,
            "endash" => self.character('–')?,
            "lquote" => self.character('‘')?,
            "rquote" => self.character('’')?,
            "ldblquote" => self.character('“')?,
            "rdblquote" => self.character('”')?,
            "bullet" => self.character('•')?,
            "ansicpg" if argument == Some(1252) => (),
            "rtf" if argument == Some(1) => (),
            "ansi" | "deff" | "deflang" | "f" | "fs" | "lang" | "ql" | "qr" | "qc" | "qj"
            | "keep" | "keepn" | "widctlpar" | "paperw" | "paperh" | "margl" | "margr"
            | "margt" | "margb" | "sa" | "sb" | "sl" | "slmult" | "cf" | "highlight" | "li"
            | "ri" | "fi" | "viewkind" | "fet" | "noproof" | "sectd" => (),
            _ => return Err(format!("unsupported RTF control \\{word}")),
        }
        Ok(())
    }

    fn character(&mut self, ch: char) -> Result<(), String> {
        if self.state.ignored {
            if let Some(id) = self.state.style_id {
                if ch == ';' {
                    let normalized = self.style_text.trim().to_ascii_lowercase();
                    match normalized.as_str() {
                        "normal" | "standard" => {
                            self.styles.insert(id, ParagraphStyle::Normal);
                        }
                        "heading 1" => {
                            self.styles.insert(id, ParagraphStyle::Heading1);
                        }
                        "heading 2" => {
                            self.styles.insert(id, ParagraphStyle::Heading2);
                        }
                        "heading 3" => {
                            self.styles.insert(id, ParagraphStyle::Heading3);
                        }
                        "quote" | "quotation" => {
                            self.styles.insert(id, ParagraphStyle::Quote);
                        }
                        _ => {
                            self.styles.remove(&id);
                        }
                    }
                    self.state.style_id = None;
                } else if self.style_text.len() < 128 {
                    self.style_text.push(ch);
                }
            }
            return Ok(());
        }
        if self.fallback > 0 {
            self.fallback -= 1;
            return Ok(());
        }
        if self.high.is_some() {
            return Err("incomplete RTF Unicode surrogate".into());
        }
        self.units.push(ch);
        if self.units.len() >= 4096 {
            self.drain()?;
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), String> {
        self.bytes += self.units.len();
        if self.bytes > TXT_IMPORT_MAX_BYTES {
            return Err("RTF story text exceeds 1 MiB".into());
        }
        self.paragraph.push(&self.units, self.state.marks)?;
        self.units.clear();
        Ok(())
    }
}

pub(super) fn write(docs: &Docs) -> Result<Vec<u8>, String> {
    docs.require_legacy_doc()?;
    if !docs.review.is_empty() {
        return Err("RTF export requires resolving or removing review content first".into());
    }
    let mut result = String::from(
        "{\\rtf1\\ansi\\ansicpg1252\\uc1\\deff0{\\fonttbl{\\f0\\fswiss DejaVu Sans;}}{\\stylesheet{\\s0 Normal;}{\\s1\\b\\fs44 heading 1;}{\\s2\\b\\fs34 heading 2;}{\\s3\\b\\fs28 heading 3;}{\\s4\\i Quote;}}\n",
    );
    for (index, paragraph) in docs.paragraphs.iter().enumerate() {
        let style = match paragraph.style {
            ParagraphStyle::Normal => 0,
            ParagraphStyle::Heading1 => 1,
            ParagraphStyle::Heading2 => 2,
            ParagraphStyle::Heading3 => 3,
            ParagraphStyle::Quote => 4,
        };
        let _ = write!(result, "\\pard\\plain\\s{style} ");
        let offsets = paragraph
            .text
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(paragraph.text.len()))
            .collect::<Vec<_>>();
        let mut cursor = 0;
        for run in &paragraph.runs {
            let (start, end) = (offsets[run.start], offsets[run.end]);
            encode(&mut result, &paragraph.text[cursor..start]);
            result.push('{');
            let marks = run.marks();
            for (key, value) in [
                ("b", marks.bold),
                ("i", marks.italic),
                ("ul", marks.underline),
                ("strike", marks.strike),
            ] {
                if let Some(enabled) = value {
                    let _ = write!(result, "\\{key}{} ", u8::from(enabled));
                }
            }
            encode(&mut result, &paragraph.text[start..end]);
            result.push('}');
            cursor = end;
        }
        encode(&mut result, &paragraph.text[cursor..]);
        if paragraph.page_break_after {
            result.push_str("\\page\n");
        } else if index + 1 != docs.paragraphs.len() || paragraph.text.is_empty() {
            result.push_str("\\par\n");
        }
    }
    result.push('}');
    Ok(result.into_bytes())
}

fn encode(result: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' | '{' | '}' => {
                result.push('\\');
                result.push(ch);
            }
            '\t' => result.push_str("\\tab "),
            SOFT_LINE_BREAK => result.push_str("\\line "),
            ch if ch.is_ascii() => result.push(ch),
            ch => {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    let _ = write!(result, "\\u{}?", *unit as i16);
                }
            }
        }
    }
}

fn trim_ascii(value: &[u8]) -> &[u8] {
    let start = value
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(value.len());
    let end = value
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    &value[start..end]
}

pub(super) fn windows(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    if (0x80..=0x9f).contains(&byte) {
        HIGH[(byte - 0x80) as usize]
    } else {
        char::from(byte)
    }
}
