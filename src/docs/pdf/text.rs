use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    io::{Cursor as IoCursor, Read},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::ZlibDecoder;
use kurbo::{Affine, BezPath, PathEl, Point};

use super::{
    PdfBox,
    pages::Page,
    parse::{Cursor, Dict, File, Value, get},
    placed_text::{ADVANCE, Label},
};

const PAGE_STREAM_BYTES: usize = 4 * 1024 * 1024;
const PAGE_PREVIEW_BYTES: usize = 12 * 1024 * 1024;
const MAX_PAGE_OPERATORS: usize = 70_000;
const MAX_GLYPHS: usize = 50_000;
const MAX_IMAGE_PIXELS: usize = 3_000_000;
const MAX_PAGE_IMAGE_PIXELS: usize = 4_000_000;

pub(super) struct PageView {
    drawing: String,
    lines: Vec<Vec<Glyph>>,
    pub(super) warnings: Vec<String>,
    pub(super) decoded_bytes: usize,
}

struct Glyph {
    character: char,
    bounds: PdfBox,
}

impl PageView {
    pub(super) fn text(&self) -> String {
        self.lines
            .iter()
            .map(|line| line.iter().map(|glyph| glyph.character).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn svg(
        &self,
        crop: PdfBox,
        display: [f64; 6],
        width: f64,
        height: f64,
    ) -> Result<String, String> {
        let page = Affine::new(display) * Affine::new([1.0, 0.0, 0.0, -1.0, -crop.0[0], crop.0[3]]);
        let matrix = transform(page);
        Ok(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}pt\" height=\"{height}pt\" viewBox=\"0 0 {width} {height}\"><rect width=\"{width}\" height=\"{height}\" fill=\"white\"/><g transform=\"{matrix}\">{}</g></svg>",
            self.drawing
        ))
    }
}

#[derive(Clone)]
struct Graphics {
    matrix: Affine,
    fill: String,
    stroke: String,
    width: f64,
    cap: &'static str,
    join: &'static str,
    miter: f64,
    text: TextSettings,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            matrix: Affine::IDENTITY,
            fill: "#000000".into(),
            stroke: "#000000".into(),
            width: 1.0,
            cap: "butt",
            join: "miter",
            miter: 10.0,
            text: TextSettings::default(),
        }
    }
}

#[derive(Clone)]
struct TextSettings {
    font: Vec<u8>,
    size: f64,
    horizontal: f64,
    leading: f64,
    spacing: f64,
    word_spacing: f64,
    rise: f64,
    render: i32,
}

impl Default for TextSettings {
    fn default() -> Self {
        Self {
            font: Vec::new(),
            size: 12.0,
            horizontal: 1.0,
            leading: 0.0,
            spacing: 0.0,
            word_spacing: 0.0,
            rise: 0.0,
            render: 0,
        }
    }
}

struct Font {
    family: &'static str,
    fixed_width: Option<f64>,
    normal: bool,
    bold: bool,
    italic: bool,
    first: usize,
    widths: Vec<f64>,
    known_encoding: bool,
    unicode: BTreeMap<u8, String>,
    type3: bool,
    redaction_font: bool,
}

impl Font {
    fn width(&self, byte: u8) -> f64 {
        if let Some(width) = usize::from(byte)
            .checked_sub(self.first)
            .and_then(|index| self.widths.get(index))
        {
            *width
        } else if let Some(width) = self.fixed_width {
            width
        } else if self.normal && (32..=126).contains(&byte) {
            f64::from(HELVETICA_WIDTHS[usize::from(byte - 32)])
        } else {
            600.0
        }
    }
}

const HELVETICA_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn fonts(file: &File, page: &Page) -> Result<BTreeMap<Vec<u8>, Font>, String> {
    let resource = file
        .resolve(&page.resources)?
        .dict()
        .ok_or("invalid PDF page resources")?;
    let Some(fonts) = get(resource, b"Font") else {
        return Ok(BTreeMap::new());
    };
    let fonts = file
        .resolve(fonts)?
        .dict()
        .ok_or("invalid PDF page fonts")?;
    if fonts.len() > 128 {
        return Err("PDF page exceeds 128 font resources".into());
    }
    let mut result = BTreeMap::new();
    for (key, item) in fonts {
        let Some(dict) = file.resolve(item)?.dict() else {
            continue;
        };
        let base = get(dict, b"BaseFont")
            .and_then(Value::name)
            .unwrap_or_default();
        let encoding = get(dict, b"Encoding").and_then(Value::name);
        let subtype = get(dict, b"Subtype").and_then(Value::name);
        let supported = matches!(subtype, Some(b"Type1" | b"TrueType"));
        let type3 = subtype == Some(b"Type3");
        let unicode = if type3 {
            get(dict, b"ToUnicode")
                .and_then(Value::reference)
                .and_then(|id| unicode_map(file, id).ok())
                .unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let known_encoding = (type3 && !unicode.is_empty())
            || (supported
                && (encoding == Some(b"WinAnsiEncoding") || get(dict, b"Encoding").is_none()));
        let fixed = base.starts_with(b"Courier");
        let normal = matches!(base, b"Helvetica" | b"Helvetica-Oblique");
        let first = get(dict, b"FirstChar")
            .and_then(Value::integer)
            .unwrap_or(0);
        let widths = get(dict, b"Widths")
            .map(|item| file.resolve(item))
            .transpose()?
            .and_then(Value::array)
            .unwrap_or_default()
            .iter()
            .take(256)
            .map(|value| value.number().unwrap_or(600.0))
            .collect();
        let family = if fixed {
            "Courier New, monospace"
        } else if base.starts_with(b"Times") {
            "Times New Roman, serif"
        } else {
            "Helvetica, Arial, sans-serif"
        };
        result.insert(
            key.clone(),
            Font {
                family,
                fixed_width: fixed.then_some(600.0),
                normal,
                bold: base.windows(4).any(|part| part == b"Bold"),
                italic: base.windows(7).any(|part| part == b"Oblique")
                    || base.windows(6).any(|part| part == b"Italic"),
                first,
                widths,
                known_encoding,
                unicode,
                type3,
                redaction_font: matches!(base, b"Courier" | b"Helvetica"),
            },
        );
    }
    Ok(result)
}

fn unicode_map(file: &File, id: usize) -> Result<BTreeMap<u8, String>, String> {
    let data = file.stream(id, 65536)?;
    let c_map = std::str::from_utf8(&data).map_err(|_| "unsupported PDF CMap encoding")?;
    let mut lines = c_map.lines().map(str::trim);
    let mut map = BTreeMap::new();
    while let Some(line) = lines.next() {
        let Some(prefix) = line.strip_suffix(" beginbfchar") else {
            continue;
        };
        let count = prefix
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|count| *count <= 256 && map.len() + *count <= 256)
            .ok_or("PDF CMap exceeds its simple-font entry budget")?;
        for _ in 0..count {
            let line = lines.next().ok_or("truncated PDF CMap")?;
            let mut cursor = Cursor::at(line.as_bytes(), 0);
            let mut budget = 8;
            let from = cursor.value(&mut budget)?;
            let to = cursor.value(&mut budget)?;
            let code = from
                .string()
                .filter(|bytes| bytes.len() == 1)
                .ok_or("PDF CMap requires single-byte codes")?[0];
            let bytes = to
                .string()
                .filter(|bytes| {
                    !bytes.is_empty() && bytes.len() <= 16 && bytes.len().is_multiple_of(2)
                })
                .ok_or("invalid PDF CMap Unicode mapping")?;
            let text = String::from_utf16(
                &bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect::<Vec<_>>(),
            )
            .map_err(|_| "invalid PDF CMap Unicode mapping")?;
            if cursor.peek().is_some() || map.insert(code, text).is_some() {
                return Err("invalid or duplicate PDF CMap entry".into());
            }
        }
        if lines.next() != Some("endbfchar") {
            return Err("invalid PDF CMap terminator".into());
        }
    }
    Ok(map)
}

struct Interpreter<'a> {
    file: &'a File,
    page: &'a Page,
    fonts: BTreeMap<Vec<u8>, Font>,
    stack: Vec<Graphics>,
    graphics: Graphics,
    text_matrix: Affine,
    line_matrix: Affine,
    path: BezPath,
    path_position: Point,
    in_text: bool,
    next_line: bool,
    lines: Vec<Vec<Glyph>>,
    warnings: BTreeSet<&'static str>,
    drawing: String,
    glyphs: usize,
    image_pixels: usize,
    outlines: Option<super::outline::Outlines>,
}

/// Ensure an appended overlay can return to the default page graphics state.
pub(super) fn check_overlay_state(file: &File, page: &Page) -> Result<(), String> {
    let mut remaining = PAGE_STREAM_BYTES;
    let mut budget = 250_000;
    let mut operations = 0;
    let mut graphics = 0_u32;
    let mut marked = 0_u32;
    let mut compatible = 0_u32;
    let mut text = false;
    let invalid = || {
        "PDF page has unbalanced graphics, marked content, compatibility or text state".to_owned()
    };
    for stream in &page.contents {
        let data = file.stream(*stream, remaining)?;
        remaining -= data.len();
        let mut cursor = Cursor::at(&data, 0);
        while let Some(byte) = cursor.peek() {
            if matches!(
                byte,
                b'/' | b'(' | b'[' | b'<' | b'+' | b'-' | b'.' | b'0'..=b'9'
            ) {
                cursor.value(&mut budget)?;
                continue;
            }
            operations += 1;
            if operations > MAX_PAGE_OPERATORS {
                return Err("PDF page exceeds the page overlay operator limit".into());
            }
            match cursor.word()? {
                b"BI" => {
                    return Err("Inline PDF images are outside the page overlay subset".into());
                }
                b"q" => graphics += 1,
                b"Q" => graphics = graphics.checked_sub(1).ok_or_else(invalid)?,
                b"BMC" | b"BDC" => marked += 1,
                b"EMC" => marked = marked.checked_sub(1).ok_or_else(invalid)?,
                b"BX" => compatible += 1,
                b"EX" => compatible = compatible.checked_sub(1).ok_or_else(invalid)?,
                b"BT" if !text => text = true,
                b"ET" if text => text = false,
                b"BT" | b"ET" => return Err(invalid()),
                _ => {}
            }
        }
    }
    if graphics != 0 || marked != 0 || compatible != 0 || text {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn interpret_with_placed(
    file: &File,
    page: &Page,
    placed: &[&Label],
) -> Result<PageView, String> {
    interpret_page(file, page, None, placed)
}

pub(super) fn complete(file: &File, page: &Page) -> Result<PageView, String> {
    complete_with_placed(file, page, &[])
}

pub(super) fn complete_with_placed(
    file: &File,
    page: &Page,
    placed: &[&Label],
) -> Result<PageView, String> {
    if get(&page.extras, b"Group").is_some() {
        return Err("PDF transparency groups are outside the complete redaction renderer".into());
    }
    interpret_page(file, page, Some(super::outline::Outlines::new()?), placed)
}

fn interpret_page(
    file: &File,
    page: &Page,
    outlines: Option<super::outline::Outlines>,
    placed: &[&Label],
) -> Result<PageView, String> {
    let mut data = Vec::new();
    for stream in &page.contents {
        let remaining = PAGE_STREAM_BYTES
            .checked_sub(data.len())
            .ok_or("PDF page content exceeds the preview limit")?;
        data.extend(file.stream(*stream, remaining)?);
        data.push(b'\n');
    }
    let mut interpreter = Interpreter {
        file,
        page,
        fonts: fonts(file, page)?,
        stack: Vec::new(),
        graphics: Graphics::default(),
        text_matrix: Affine::IDENTITY,
        line_matrix: Affine::IDENTITY,
        path: BezPath::new(),
        path_position: Point::ORIGIN,
        in_text: false,
        next_line: true,
        lines: Vec::new(),
        warnings: BTreeSet::new(),
        drawing: String::new(),
        glyphs: 0,
        image_pixels: 0,
        outlines,
    };
    let mut cursor = Cursor::at(&data, 0);
    let mut args = Vec::new();
    let mut budget = 250_000;
    let mut operations = 0;
    while let Some(byte) = cursor.peek() {
        if matches!(
            byte,
            b'/' | b'(' | b'[' | b'<' | b'+' | b'-' | b'.' | b'0'..=b'9'
        ) {
            if args.len() == 64 {
                return Err("PDF operator has too many operands".into());
            }
            args.push(cursor.value(&mut budget)?);
        } else {
            let operator = cursor.word()?;
            operations += 1;
            if operations > MAX_PAGE_OPERATORS {
                return Err("PDF page exceeds the preview operator limit".into());
            }
            if operator == b"BI" {
                interpreter.inline_image(&mut cursor, &mut budget)?;
            } else {
                interpreter.operation(operator, &args)?;
            }
            args.clear();
        }
        if interpreter.drawing.len() > PAGE_PREVIEW_BYTES {
            return Err("PDF page preview exceeds its drawing limit".into());
        }
    }
    if !args.is_empty() {
        return Err("PDF page content has unused operands".into());
    }
    if interpreter.outlines.is_some() {
        if !interpreter.stack.is_empty() || interpreter.in_text {
            return Err("unbalanced PDF page graphics or text state".into());
        }
        if let Some(reason) = interpreter.warnings.first() {
            return Err((*reason).to_owned());
        }
    }
    if !placed.is_empty() {
        interpreter.show_placed(placed)?;
    }
    Ok(PageView {
        drawing: interpreter.drawing,
        lines: interpreter.lines,
        warnings: interpreter
            .warnings
            .into_iter()
            .map(str::to_owned)
            .collect(),
        decoded_bytes: data.len(),
    })
}

impl Interpreter<'_> {
    fn show_placed(&mut self, placed: &[&Label]) -> Result<(), String> {
        // The source has already rendered. This private key only exists while
        // drawing the placed text and cannot collide with a source font.
        let font = b"".to_vec();
        self.fonts.insert(
            font.clone(),
            Font {
                family: "Courier New, monospace",
                fixed_width: Some(1000.0 * ADVANCE),
                normal: false,
                bold: false,
                italic: false,
                first: 0,
                widths: Vec::new(),
                known_encoding: true,
                unicode: BTreeMap::new(),
                type3: false,
                redaction_font: true,
            },
        );
        self.graphics = Graphics::default();
        self.graphics.text.font = font;
        self.in_text = true;
        for label in placed {
            self.next_line = true;
            self.graphics.text.size = label.size;
            let [x, y] = label.baseline;
            self.text_matrix = Affine::translate((x, y));
            self.show(&label.encoded()?)?;
            if self.drawing.len() > PAGE_PREVIEW_BYTES {
                return Err("PDF page preview exceeds its drawing limit".into());
            }
        }
        Ok(())
    }

    fn operation(&mut self, op: &[u8], args: &[Value]) -> Result<(), String> {
        let n = |index: usize| {
            args.get(index)
                .and_then(Value::number)
                .filter(|value| value.abs() <= 100_000.0)
                .ok_or_else(|| format!("invalid operands for PDF {}", String::from_utf8_lossy(op)))
        };
        let point = |index| Ok::<_, String>(Point::new(n(index)?, n(index + 1)?));
        let matrix = || Ok::<_, String>(Affine::new([n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?]));
        match op {
            b"q" => {
                if self.stack.len() == 64 {
                    return Err("PDF graphics stack exceeds its limit".into());
                }
                self.stack.push(self.graphics.clone());
            }
            b"Q" => self.graphics = self.stack.pop().ok_or("unbalanced PDF graphics restore")?,
            b"cm" => {
                self.graphics.matrix *= matrix()?;
                if self
                    .graphics
                    .matrix
                    .as_coeffs()
                    .iter()
                    .any(|value| value.abs() > 1e10 || !value.is_finite())
                {
                    return Err("PDF graphics transform exceeds the preview range".into());
                }
            }
            b"rg" => self.graphics.fill = color(n(0)?, n(1)?, n(2)?),
            b"RG" => self.graphics.stroke = color(n(0)?, n(1)?, n(2)?),
            b"g" => {
                let gray = n(0)?;
                self.graphics.fill = color(gray, gray, gray);
            }
            b"G" => {
                let gray = n(0)?;
                self.graphics.stroke = color(gray, gray, gray);
            }
            b"k" | b"K" => {
                if self.outlines.is_some() {
                    return Err("CMYK content is outside the complete redaction renderer".into());
                }
                let (c, m, y, k) = (n(0)?, n(1)?, n(2)?, n(3)?);
                let ink = color(
                    (1.0 - c) * (1.0 - k),
                    (1.0 - m) * (1.0 - k),
                    (1.0 - y) * (1.0 - k),
                );
                if op == b"k" {
                    self.graphics.fill = ink;
                } else {
                    self.graphics.stroke = ink;
                }
            }
            b"w" => self.graphics.width = n(0)?.max(0.0),
            b"J" => {
                self.graphics.cap = match n(0)? {
                    0.0 => "butt",
                    1.0 => "round",
                    2.0 => "square",
                    _ => return Err("invalid PDF stroke cap".into()),
                }
            }
            b"j" => {
                self.graphics.join = match n(0)? {
                    0.0 => "miter",
                    1.0 => "round",
                    2.0 => "bevel",
                    _ => return Err("invalid PDF stroke join".into()),
                }
            }
            b"M" => {
                let limit = n(0)?;
                if limit < 1.0 {
                    return Err("invalid PDF stroke miter limit".into());
                }
                self.graphics.miter = limit;
            }
            b"m" => {
                self.path_position = self.graphics.matrix * point(0)?;
                self.path.move_to(self.path_position);
            }
            b"l" => {
                self.path_position = self.graphics.matrix * point(0)?;
                self.path.line_to(self.path_position);
            }
            b"c" | b"v" | b"y" => {
                let map = self.graphics.matrix;
                let (a, b, c) = match op {
                    b"c" => (map * point(0)?, map * point(2)?, map * point(4)?),
                    b"v" => (self.path_position, map * point(0)?, map * point(2)?),
                    _ => {
                        let last = map * point(2)?;
                        (map * point(0)?, last, last)
                    }
                };
                self.path.curve_to(a, b, c);
                self.path_position = c;
            }
            b"h" => self.close_path(),
            b"re" => {
                let (x, y, w, h) = (n(0)?, n(1)?, n(2)?, n(3)?);
                let m = self.graphics.matrix;
                self.path.move_to(m * Point::new(x, y));
                self.path.line_to(m * Point::new(x + w, y));
                self.path.line_to(m * Point::new(x + w, y + h));
                self.path.line_to(m * Point::new(x, y + h));
                self.close_path();
            }
            b"n" => self.path = BezPath::new(),
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" => {
                if matches!(op, b"s" | b"b" | b"b*") {
                    self.close_path();
                }
                self.paint(
                    !matches!(op, b"S" | b"s"),
                    !matches!(op, b"f" | b"F" | b"f*"),
                    op.ends_with(b"*"),
                )?;
            }
            b"BT" => {
                self.in_text = true;
                self.text_matrix = Affine::IDENTITY;
                self.line_matrix = Affine::IDENTITY;
                self.next_line = true;
            }
            b"ET" => self.in_text = false,
            b"Tf" => {
                self.graphics.text.font = args
                    .first()
                    .and_then(Value::name)
                    .ok_or("invalid PDF font name")?
                    .to_vec();
                self.graphics.text.size = n(1)?;
            }
            b"Tc" => self.graphics.text.spacing = n(0)?,
            b"Tw" => self.graphics.text.word_spacing = n(0)?,
            b"Tz" => self.graphics.text.horizontal = n(0)? / 100.0,
            b"Ts" => self.graphics.text.rise = n(0)?,
            b"TL" => self.graphics.text.leading = n(0)?,
            b"Tr" => self.graphics.text.render = n(0)? as i32,
            b"Tm" => {
                self.text_matrix = matrix()?;
                self.line_matrix = self.text_matrix;
                self.next_line = true;
            }
            b"Td" | b"TD" => {
                let (x, y) = (n(0)?, n(1)?);
                if op == b"TD" {
                    self.graphics.text.leading = -y;
                }
                self.line(x, y);
            }
            b"T*" => self.line(0.0, -self.graphics.text.leading),
            b"Tj" | b"'" | b"\"" => {
                if op != b"Tj" {
                    if op == b"\"" {
                        self.graphics.text.word_spacing = n(0)?;
                        self.graphics.text.spacing = n(1)?;
                    }
                    self.line(0.0, -self.graphics.text.leading);
                }
                self.show(
                    args.last()
                        .and_then(Value::string)
                        .ok_or("missing PDF text string")?,
                )?;
            }
            b"TJ" => {
                for item in args
                    .first()
                    .and_then(Value::array)
                    .ok_or("missing PDF text array")?
                {
                    match item {
                        Value::Num(adjust) => self.advance(
                            -adjust / 1000.0
                                * self.graphics.text.size
                                * self.graphics.text.horizontal,
                        ),
                        Value::String(bytes) => self.show(bytes)?,
                        _ => return Err("invalid PDF text array operand".into()),
                    }
                }
            }
            b"Do" => {
                let name = args
                    .first()
                    .and_then(Value::name)
                    .ok_or("missing PDF XObject name")?;
                if self.image(name).is_err() {
                    self.warnings
                        .insert("An embedded graphic is outside the local preview subset.");
                }
            }
            b"BI" => return Err("inline PDF images are outside the local preview subset".into()),
            b"BMC" | b"BDC" | b"EMC" | b"MP" | b"DP" | b"i" => {
                if self.outlines.is_some() && args.first().and_then(Value::name) == Some(b"OC") {
                    return Err(
                        "optional PDF layers are outside the complete redaction renderer".into(),
                    );
                }
            }
            b"W" | b"W*" | b"d" | b"gs" | b"sh" | b"CS" | b"cs" | b"SC" | b"SCN" | b"sc"
            | b"scn" => {
                self.warnings
                    .insert("Some PDF graphics effects are simplified in the local preview.");
            }
            _ => {
                self.warnings
                    .insert("Some PDF content operations are outside the local preview subset.");
            }
        }
        Ok(())
    }

    fn close_path(&mut self) {
        if self.path.elements().is_empty() {
            return;
        }
        self.path.close_path();
        if let Some(PathEl::MoveTo(point)) = self
            .path
            .elements()
            .iter()
            .rev()
            .find(|el| matches!(el, PathEl::MoveTo(_)))
        {
            self.path_position = *point;
        }
    }

    fn paint(&mut self, fill: bool, stroke: bool, evenodd: bool) -> Result<(), String> {
        if self.path.elements().is_empty() {
            return Ok(());
        }
        let [a, b, c, d, _, _] = self.graphics.matrix.as_coeffs();
        let sx = a.hypot(b);
        let sy = c.hypot(d);
        if self.outlines.is_some()
            && stroke
            && (self.graphics.width == 0.0
                || (sx - sy).abs() > 1e-7 * sx.max(sy)
                || (a * c + b * d).abs() > 1e-7 * sx * sy)
        {
            return Err(
                "hairline or nonuniform PDF strokes are outside the complete redaction renderer"
                    .into(),
            );
        }
        let width = (sx * self.graphics.width).max(0.05);
        let (cap, join, miter) = (self.graphics.cap, self.graphics.join, self.graphics.miter);
        let fill = if fill {
            self.graphics.fill.as_str()
        } else {
            "none"
        };
        let stroke = if stroke {
            self.graphics.stroke.as_str()
        } else {
            "none"
        };
        let rule = if evenodd { "evenodd" } else { "nonzero" };
        write!(self.drawing,"<path d=\"{}\" fill=\"{fill}\" fill-rule=\"{rule}\" stroke=\"{stroke}\" stroke-width=\"{width}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"{join}\" stroke-miterlimit=\"{miter}\"/>",self.path.to_svg()).unwrap();
        self.path = BezPath::new();
        Ok(())
    }

    fn advance(&mut self, x: f64) {
        self.text_matrix *= Affine::translate((x, 0.0));
    }

    fn line(&mut self, x: f64, y: f64) {
        self.line_matrix *= Affine::translate((x, y));
        self.text_matrix = self.line_matrix;
        self.next_line |= y != 0.0;
    }

    fn show(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !self.in_text
            || self.graphics.text.size.abs() < 0.0001
            || self.graphics.text.horizontal.abs() < 0.0001
        {
            return Ok(());
        }
        let text = self.graphics.text.clone();
        let Some(font) = self.fonts.get(&text.font) else {
            self.warnings
                .insert("Text using an unknown PDF font was omitted from preview and search.");
            return Ok(());
        };
        if self.outlines.is_some()
            && text.render != 3
            && (text.render != 0
                || text.size <= 0.0
                || text.horizontal <= 0.0
                || !font.redaction_font)
        {
            return Err("visible text needs a supported regular PDF base font for complete redaction rendering".into());
        }
        if !font.known_encoding {
            self.warnings
                .insert("An unsupported PDF font encoding was omitted from preview and search.");
            return Ok(());
        }
        if !font.normal && font.fixed_width.is_none() && font.widths.is_empty() {
            self.warnings
                .insert("Some text positions use estimated font widths.");
        }
        self.glyphs += bytes.len();
        if self.glyphs > MAX_GLYPHS {
            return Err("PDF page exceeds the preview glyph limit".into());
        }
        let family = font.family;
        let style = if font.italic { "italic" } else { "normal" };
        let weight = if font.bold { "bold" } else { "normal" };
        let type3 = font.type3;
        if type3 && text.render != 3 {
            self.warnings
                .insert("Visible custom PDF font glyphs are omitted from the local preview.");
        }
        let shapes = bytes
            .iter()
            .map(|byte| {
                (
                    font.width(*byte),
                    font.unicode.get(byte).cloned().unwrap_or_else(|| {
                        if type3 {
                            "�".into()
                        } else {
                            win_ansi(*byte).to_string()
                        }
                    }),
                )
            })
            .collect::<Vec<_>>();
        for (width, chars) in shapes {
            let glyph_width = width / 1000.0 * text.size * text.horizontal;
            let advance = glyph_width
                + (text.spacing + if chars == " " { text.word_spacing } else { 0.0 })
                    * text.horizontal;
            let matrix =
                self.graphics.matrix * self.text_matrix * Affine::translate((0.0, text.rise));
            let pdf_box = PdfBox([
                glyph_width.min(0.0),
                -text.size.abs() * 0.2,
                glyph_width.max(0.01),
                text.size.abs() * 0.8,
            ])
            .transformed(matrix.as_coeffs());
            if let Ok(bounds) = self
                .page
                .crop
                .source_bounds(pdf_box)
                .intersection(self.page.crop.local())
            {
                if self.next_line || self.lines.is_empty() {
                    self.lines.push(Vec::new());
                    self.next_line = false;
                }
                for ch in chars.chars().filter(|ch| !ch.is_control()) {
                    self.lines.last_mut().unwrap().push(Glyph {
                        character: ch,
                        bounds,
                    });
                }
            }
            if text.render != 3 && !type3 && chars != " " {
                if let Some(outlines) = &mut self.outlines {
                    let mut visible = chars.chars().filter(|ch| !ch.is_control());
                    let ch = visible
                        .next()
                        .ok_or("PDF text glyph cannot be rendered completely")?;
                    if visible.next().is_some() || ch == '�' {
                        return Err("PDF text glyph cannot be rendered completely".into());
                    }
                    let path = outlines.path(ch, matrix, text.size, glyph_width)?;
                    if !path.is_empty() {
                        write!(
                            self.drawing,
                            "<path fill=\"{}\" d=\"{path}\"/>",
                            self.graphics.fill
                        )
                        .unwrap();
                    }
                    self.advance(advance);
                    continue;
                }
                let matrix = transform(matrix * Affine::scale_non_uniform(text.horizontal, -1.0));
                let fill = &self.graphics.fill;
                write!(self.drawing,"<text font-family=\"{family}\" font-style=\"{style}\" font-weight=\"{weight}\" font-size=\"{}\" fill=\"{fill}\" transform=\"{matrix}\">",text.size.abs()).unwrap();
                for ch in chars.chars().filter(|ch| !ch.is_control()) {
                    escape(&mut self.drawing, ch);
                }
                self.drawing.push_str("</text>");
            }
            self.advance(advance);
        }
        Ok(())
    }

    fn image(&mut self, name: &[u8]) -> Result<(), String> {
        let resources = self
            .file
            .resolve(&self.page.resources)?
            .dict()
            .ok_or("invalid PDF resources")?;
        let objects = get(resources, b"XObject").ok_or("missing PDF XObject resources")?;
        let objects = self
            .file
            .resolve(objects)?
            .dict()
            .ok_or("invalid PDF XObject resources")?;
        let id = get(objects, name)
            .and_then(Value::reference)
            .ok_or("unknown PDF XObject")?;
        let dict = self.file.dict(id)?;
        if get(dict, b"Subtype").and_then(Value::name) != Some(b"Image")
            || get(dict, b"SMask").is_some()
            || get(dict, b"Mask").is_some()
            || get(dict, b"Decode").is_some()
        {
            return Err("unsupported PDF image resource".into());
        }
        let width = get(dict, b"Width")
            .and_then(Value::integer)
            .ok_or("invalid PDF image width")?;
        let height = get(dict, b"Height")
            .and_then(Value::integer)
            .ok_or("invalid PDF image height")?;
        let pixels = width
            .checked_mul(height)
            .filter(|count| (1..=MAX_IMAGE_PIXELS).contains(count))
            .ok_or("PDF image exceeds preview dimensions")?;
        if self.image_pixels + pixels > MAX_PAGE_IMAGE_PIXELS {
            return Err("PDF page image pixels exceed preview limit".into());
        }
        let channels = match get(dict, b"ColorSpace").and_then(Value::name) {
            Some(b"DeviceRGB") => 3,
            Some(b"DeviceGray") => 1,
            _ => return Err("unsupported PDF image color space".into()),
        };
        if get(dict, b"BitsPerComponent").and_then(Value::integer) != Some(8) {
            return Err("unsupported PDF image bit depth".into());
        }
        let (mime, encoded) = if get(dict, b"Filter").and_then(Value::name) == Some(b"DCTDecode") {
            let object = self.file.object(id)?;
            let range = object.stream.clone().ok_or("missing PDF JPEG stream")?;
            let bytes = &self.file.bytes[range];
            let reader =
                image::ImageReader::with_format(IoCursor::new(bytes), image::ImageFormat::Jpeg);
            if reader
                .into_dimensions()
                .map_err(|error| error.to_string())?
                != (width as u32, height as u32)
            {
                return Err("PDF JPEG dimensions disagree with the resource".into());
            }
            ("jpeg", STANDARD.encode(bytes))
        } else {
            let data = self.file.stream(id, pixels * channels)?;
            if data.len() != pixels * channels {
                return Err("invalid PDF image stream size".into());
            }
            let mut rgba = Vec::with_capacity(pixels * 4);
            for sample in data.chunks_exact(channels) {
                if channels == 3 {
                    rgba.extend_from_slice(&[sample[0], sample[1], sample[2], 255]);
                } else {
                    rgba.extend_from_slice(&[sample[0], sample[0], sample[0], 255]);
                }
            }
            (
                "png",
                STANDARD.encode(crate::png_render::encode_png(
                    width as u32,
                    height as u32,
                    rgba,
                )?),
            )
        };
        self.embed_image(mime, encoded, pixels);
        Ok(())
    }

    fn embed_image(&mut self, mime: &str, encoded: String, pixels: usize) {
        self.image_pixels += pixels;
        let matrix = transform(self.graphics.matrix * Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, 1.0]));
        write!(self.drawing,"<image width=\"1\" height=\"1\" preserveAspectRatio=\"none\" transform=\"{matrix}\" href=\"data:image/{mime};base64,{encoded}\"/>").unwrap();
    }

    fn inline_image(&mut self, cursor: &mut Cursor<'_>, budget: &mut usize) -> Result<(), String> {
        let mut dict = Dict::new();
        loop {
            if cursor.peek() != Some(b'/') {
                if cursor.word()? != b"ID" {
                    return Err("invalid PDF inline image header".into());
                }
                break;
            }
            let Value::Name(name) = cursor.value(budget)? else {
                unreachable!()
            };
            if dict.len() > 16 || dict.insert(name, cursor.value(budget)?).is_some() {
                return Err("unsupported PDF inline image header".into());
            }
        }
        let info = |short: &[u8], long: &[u8]| get(&dict, short).or_else(|| get(&dict, long));
        let width = info(b"W", b"Width")
            .and_then(Value::integer)
            .ok_or("invalid inline PDF width")?;
        let height = info(b"H", b"Height")
            .and_then(Value::integer)
            .ok_or("invalid inline PDF height")?;
        let pixels = width
            .checked_mul(height)
            .filter(|count| (1..=MAX_IMAGE_PIXELS).contains(count))
            .ok_or("inline PDF image exceeds its pixel budget")?;
        if self.image_pixels + pixels > MAX_PAGE_IMAGE_PIXELS
            || info(b"BPC", b"BitsPerComponent").and_then(Value::integer) != Some(8)
        {
            return Err("inline PDF image exceeds the preview limits".into());
        }
        let channels = match info(b"CS", b"ColorSpace").and_then(Value::name) {
            Some(b"RGB" | b"DeviceRGB") => 3,
            Some(b"G" | b"DeviceGray") => 1,
            _ => return Err("unsupported inline PDF color space".into()),
        };
        let filters = info(b"F", b"Filter")
            .and_then(Value::array)
            .filter(|filters| filters.len() == 2);
        if !filters.is_some_and(|f| {
            matches!(f[0].name(), Some(b"ASCIIHexDecode" | b"AHx"))
                && matches!(f[1].name(), Some(b"FlateDecode" | b"Fl"))
        }) {
            return Err(
                "inline PDF preview requires ASCIIHexDecode followed by FlateDecode".into(),
            );
        }
        let predictor = match info(b"DP", b"DecodeParms") {
            None => false,
            Some(value) => {
                let params = value
                    .array()
                    .filter(|params| params.len() == 2 && matches!(params[0], Value::Null))
                    .and_then(|params| params[1].dict())
                    .ok_or("invalid inline PDF predictor dictionary")?;
                if get(params, b"Predictor").and_then(Value::integer) != Some(15)
                    || get(params, b"Columns").and_then(Value::integer) != Some(width)
                    || get(params, b"Colors").and_then(Value::integer) != Some(channels)
                    || get(params, b"BitsPerComponent").and_then(Value::integer) != Some(8)
                {
                    return Err("unsupported inline PDF predictor".into());
                }
                true
            }
        };
        let compressed = cursor.inline_hex()?;
        if cursor.word()? != b"EI" {
            return Err("inline PDF image has no EI terminator".into());
        }
        let stride = width * channels;
        let length = (stride + usize::from(predictor)) * height;
        let mut decoded = Vec::new();
        ZlibDecoder::new(compressed.as_slice())
            .take(length as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|error| format!("invalid inline PDF image data: {error}"))?;
        if decoded.len() != length {
            return Err("inline PDF image data has the wrong size".into());
        }
        let pixels_data = if predictor {
            unfilter_rows(&decoded, stride, channels)?
        } else {
            decoded
        };
        let mut rgba = Vec::with_capacity(pixels * 4);
        for sample in pixels_data.chunks_exact(channels) {
            if channels == 3 {
                rgba.extend_from_slice(&[sample[0], sample[1], sample[2], 255]);
            } else {
                rgba.extend_from_slice(&[sample[0], sample[0], sample[0], 255]);
            }
        }
        let png = crate::png_render::encode_png(width as u32, height as u32, rgba)?;
        self.embed_image("png", STANDARD.encode(png), pixels);
        Ok(())
    }
}

fn unfilter_rows(encoded: &[u8], stride: usize, channels: usize) -> Result<Vec<u8>, String> {
    let mut decoded = Vec::<u8>::with_capacity(encoded.len());
    for (row, source) in encoded.chunks_exact(stride + 1).enumerate() {
        let start = decoded.len();
        for (column, &byte) in source[1..].iter().enumerate() {
            let left = if column >= channels {
                decoded[start + column - channels]
            } else {
                0
            };
            let above = if row > 0 {
                decoded[start - stride + column]
            } else {
                0
            };
            let diagonal = if row > 0 && column >= channels {
                decoded[start - stride + column - channels]
            } else {
                0
            };
            let predicted = match source[0] {
                0 => 0,
                1 => left,
                2 => above,
                3 => ((u16::from(left) + u16::from(above)) / 2) as u8,
                4 => paeth(left, above, diagonal),
                _ => return Err("unknown inline PDF PNG predictor".into()),
            };
            decoded.push(byte.wrapping_add(predicted));
        }
    }
    Ok(decoded)
}

fn paeth(left: u8, above: u8, diagonal: u8) -> u8 {
    let [a, b, c] = [left, above, diagonal].map(i16::from);
    let estimate = a + b - c;
    let [da, db, dc] = [
        (estimate - a).abs(),
        (estimate - b).abs(),
        (estimate - c).abs(),
    ];
    if da <= db && da <= dc {
        left
    } else if db <= dc {
        above
    } else {
        diagonal
    }
}

fn color(r: f64, g: f64, b: f64) -> String {
    let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}
fn transform(matrix: Affine) -> String {
    let [a, b, c, d, e, f] = matrix.as_coeffs();
    format!("matrix({a} {b} {c} {d} {e} {f})")
}
fn escape(output: &mut String, ch: char) {
    match ch {
        '&' => output.push_str("&amp;"),
        '<' => output.push_str("&lt;"),
        '>' => output.push_str("&gt;"),
        '\u{FFFE}' | '\u{FFFF}' => output.push('�'),
        _ => output.push(ch),
    }
}

pub(super) fn win_ansi(byte: u8) -> char {
    const EXTENDED: [char; 32] = [
        '€', '\u{FFFD}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{FFFD}', 'Ž',
        '\u{FFFD}', '\u{FFFD}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
        '\u{FFFD}', 'ž', 'Ÿ',
    ];
    if (0x80..=0x9f).contains(&byte) {
        EXTENDED[usize::from(byte - 0x80)]
    } else {
        char::from(byte)
    }
}

pub(super) fn find_ocr<'a>(
    words: impl Iterator<Item = (&'a str, PdfBox)>,
    query: &str,
) -> Vec<(PdfBox, String)> {
    let mut glyphs = Vec::new();
    for (word, bounds) in words {
        if !glyphs.is_empty() {
            glyphs.push(Glyph {
                character: ' ',
                bounds,
            });
        }
        glyphs.extend(word.chars().map(|character| Glyph { character, bounds }));
    }
    let view = PageView {
        drawing: String::new(),
        lines: vec![glyphs],
        warnings: Vec::new(),
        decoded_bytes: 0,
    };
    find(&view, query)
}

pub(super) fn find(view: &PageView, query: &str) -> Vec<(PdfBox, String)> {
    let needle = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .chars()
        .collect::<Vec<_>>();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut folded = Vec::new();
    let mut mappings = Vec::new();
    let mut glyphs = Vec::new();
    let mut line_breaks = BTreeSet::new();
    for line in &view.lines {
        if !folded.is_empty() && folded.last() != Some(&' ') {
            folded.push(' ');
            mappings.push(None);
            line_breaks.insert(glyphs.len());
        }
        for glyph in line {
            let index = glyphs.len();
            glyphs.push(glyph);
            if glyph.character.is_whitespace() {
                if !folded.is_empty() && folded.last() != Some(&' ') {
                    folded.push(' ');
                    mappings.push(Some(index));
                }
            } else {
                for lower in glyph.character.to_lowercase() {
                    folded.push(lower);
                    mappings.push(Some(index));
                }
            }
        }
    }
    let mut results = Vec::new();
    for (index, window) in folded.windows(needle.len()).enumerate() {
        if window != needle.as_slice() {
            continue;
        }
        let positions = &mappings[index..index + needle.len()];
        let Some(start) = positions.iter().flatten().next().copied() else {
            continue;
        };
        let Some(end) = positions.iter().flatten().next_back().copied() else {
            continue;
        };
        let [x0, y0, x1, y1] = glyphs[start].bounds.0;
        let bounds =
            glyphs[start..=end]
                .iter()
                .fold([x0, y0, x1, y1], |[x0, y0, x1, y1], glyph| {
                    let [a, b, c, d] = glyph.bounds.0;
                    [x0.min(a), y0.min(b), x1.max(c), y1.max(d)]
                });
        let mut snippet = String::new();
        for (offset, glyph) in glyphs[start..=end].iter().enumerate() {
            if offset != 0 && line_breaks.contains(&(start + offset)) {
                snippet.push(' ');
            }
            snippet.push(glyph.character);
        }
        results.push((PdfBox(bounds), snippet));
        if results.len() == 4096 {
            break;
        }
    }
    results
}
