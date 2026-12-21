use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

mod author;
pub(crate) use author::AddField;
pub(super) use author::AuthoredField;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Pdf, PdfBox,
    pages::{self, Page},
    parse::{self, File, Value as Object, get},
};

pub const PDF_MAX_FIELDS: usize = 256;
pub const PDF_MAX_FIELD_WIDGETS: usize = 512;
pub const PDF_MAX_FIELD_BYTES: usize = 4096;

const READ_ONLY: usize = 1;
const REQUIRED: usize = 2;
const MULTILINE: usize = 1 << 12;
const RADIO: usize = 1 << 15;
const PUSH: usize = 1 << 16;
const TEXT_ALLOWED: usize = 7 | MULTILINE | (1 << 22);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum PdfFieldValue {
    Text(String),
    Checked(bool),
}

#[derive(Clone, Debug)]
pub(super) enum FieldKind {
    Text {
        multiline: bool,
        max_len: Option<usize>,
    },
    Checkbox {
        on: Vec<u8>,
    },
}

impl FieldKind {
    fn label(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Checkbox { .. } => "checkbox",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Widget {
    object: usize,
    pub(super) page: usize,
    pub(super) bounds: PdfBox,
    pub(super) flags: usize,
    pub(super) rotation: i32,
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    pub(super) object: usize,
    authored_id: Option<String>,
    pub(super) name: String,
    pub(super) kind: FieldKind,
    pub(super) flags: usize,
    pub(super) widgets: Vec<Widget>,
    pub(super) initial: PdfFieldValue,
    pub(super) default: Option<PdfFieldValue>,
}

#[derive(Debug, Default)]
pub(super) struct Form {
    pub(super) fields: Vec<Field>,
}

impl Form {
    pub(super) fn read(file: &File, pages: &[Page]) -> Result<Self, String> {
        let catalog = file.dict(file.root)?;
        let widgets = pages
            .iter()
            .flat_map(|page| page.widgets.iter().map(move |id| (*id, page)))
            .collect::<BTreeMap<_, _>>();
        let widget_count = pages.iter().map(|page| page.widgets.len()).sum::<usize>();
        if widget_count > PDF_MAX_FIELD_WIDGETS || widgets.len() != widget_count {
            return Err("PDF widgets are duplicated or exceed the form limit".into());
        }
        let Some(form) = get(catalog, b"AcroForm") else {
            if widget_count != 0 {
                return Err("PDF widgets have no AcroForm".into());
            }
            return Ok(Self::default());
        };
        let form = file.resolve(form)?.dict().ok_or("invalid PDF AcroForm")?;
        if get(form, b"CO").is_some_and(|value| value.array().is_none_or(|array| !array.is_empty()))
            || get(form, b"SigFlags").is_some_and(|value| value.integer() != Some(0))
        {
            return Err("calculated and signed PDF forms are outside the editable subset".into());
        }
        let fields = get(form, b"Fields").ok_or("PDF form has no field list")?;
        let fields = file
            .resolve(fields)?
            .array()
            .ok_or("invalid PDF form field list")?;
        if fields.len() > PDF_MAX_FIELDS {
            return Err(format!("PDF form exceeds {PDF_MAX_FIELDS} fields"));
        }
        let mut used = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut output = Vec::with_capacity(fields.len());
        for value in fields {
            let id = value
                .reference()
                .ok_or("PDF fields must be indirect objects")?;
            let dict = file.dict(id)?;
            let name = get(dict, b"T").ok_or("PDF field has no partial name")?;
            let name = pages::decode_string(
                file.resolve(name)?
                    .string()
                    .ok_or("invalid PDF field name")?,
            )?;
            if name.trim().is_empty()
                || name.contains('.')
                || !super::valid_text(&name, 256)
                || !names.insert(name.clone())
            {
                return Err("PDF forms require unique, flat, nonempty field names".into());
            }
            let flags = get(dict, b"Ff")
                .map(|value| file.resolve(value))
                .transpose()?
                .map(|value| value.integer().ok_or("invalid PDF field flags"))
                .transpose()?
                .unwrap_or(0);
            let home = get(dict, b"Subtype").and_then(Object::name) == Some(b"Widget");
            let ids = match get(dict, b"Kids") {
                Some(kids) if !home => file
                    .resolve(kids)?
                    .array()
                    .ok_or("invalid PDF field widgets")?
                    .iter()
                    .map(|widget| widget.reference().ok_or("PDF widgets must be indirect"))
                    .collect::<Result<Vec<_>, _>>()?,
                None if home => vec![id],
                _ => return Err("PDF form fields require a flat widget list".into()),
            };
            if ids.is_empty() || ids.len() > PDF_MAX_FIELD_WIDGETS {
                return Err("invalid PDF field widget count".into());
            }
            let mut locations = Vec::new();
            for widget in ids {
                let page = *widgets
                    .get(&widget)
                    .ok_or("PDF widget is not attached to a page")?;
                if !used.insert(widget) {
                    return Err("PDF widget belongs to more than one field".into());
                }
                let data = file.dict(widget)?;
                if widget != id
                    && (get(data, b"Parent").and_then(Object::reference) != Some(id)
                        || get(data, b"T").is_some()
                        || get(data, b"FT").is_some()
                        || get(data, b"Kids").is_some())
                {
                    return Err("nested PDF named fields are outside the editable subset".into());
                }
                if get(data, b"P").is_some()
                    && get(data, b"P").and_then(Object::reference) != Some(page.object)
                {
                    return Err("PDF widget has an inconsistent page reference".into());
                }
                let bounds = page.crop.source_bounds(pages::rect(
                    file,
                    get(data, b"Rect").ok_or("PDF widget has no rectangle")?,
                )?);
                bounds.verify_within(page.crop)?;
                let flags = get(data, b"F")
                    .map(|value| file.resolve(value))
                    .transpose()?
                    .map(|value| value.integer().ok_or("invalid PDF widget flags"))
                    .transpose()?
                    .unwrap_or(4);
                let rotation = get(data, b"MK")
                    .map(|value| file.resolve(value))
                    .transpose()?
                    .and_then(Object::dict)
                    .and_then(|dict| get(dict, b"R"))
                    .and_then(Object::number)
                    .unwrap_or(0.0);
                if rotation != 0.0 || flags > 1023 {
                    return Err("unsupported PDF widget rotation or flags".into());
                }
                locations.push(Widget {
                    object: widget,
                    page: page.object,
                    bounds,
                    flags,
                    rotation: 0,
                });
            }

            let kind = match get(dict, b"FT").and_then(Object::name) {
                Some(b"Tx") if flags & !TEXT_ALLOWED == 0 => {
                    let max_len = get(dict, b"MaxLen")
                        .map(|value| file.resolve(value))
                        .transpose()?
                        .map(|value| {
                            value
                                .integer()
                                .filter(|length| (1..=PDF_MAX_FIELD_BYTES).contains(length))
                                .ok_or("unsupported PDF form text length")
                        })
                        .transpose()?;
                    FieldKind::Text {
                        multiline: flags & MULTILINE != 0,
                        max_len,
                    }
                }
                Some(b"Btn") if flags & (RADIO | PUSH) == 0 && flags & !7 == 0 => {
                    let mut on = None;
                    for widget in &locations {
                        let appearance = checkbox_appearance(file, widget.object)?;
                        if on.as_deref().is_some_and(|last| last != appearance) {
                            return Err(
                                "PDF checkbox widgets must share their checked appearance name"
                                    .into(),
                            );
                        }
                        on = Some(appearance.to_vec());
                    }
                    FieldKind::Checkbox {
                        on: on.expect("checked nonempty widgets"),
                    }
                }
                _ => {
                    return Err(
                        "editable PDF forms support plain text fields and checkboxes".into(),
                    );
                }
            };
            let fallback = match kind {
                FieldKind::Text { .. } => PdfFieldValue::Text(String::new()),
                FieldKind::Checkbox { .. } => PdfFieldValue::Checked(false),
            };
            let initial = get(dict, b"V")
                .map(|value| decode(file, &kind, value))
                .transpose()?
                .unwrap_or(fallback);
            let default = get(dict, b"DV")
                .map(|value| decode(file, &kind, value))
                .transpose()?;
            let field = Field {
                object: id,
                authored_id: None,
                name,
                kind,
                flags,
                widgets: locations,
                initial,
                default,
            };
            field.validate(&field.initial)?;
            if let Some(default) = &field.default {
                field.validate(default)?;
            }
            output.push(field);
        }
        if used.len() != widgets.len() {
            return Err("PDF page contains an unattached form widget".into());
        }
        Ok(Self { fields: output })
    }

    pub(super) fn field(&self, id: &str) -> Result<&Field, String> {
        self.fields
            .iter()
            .find(|field| field.id() == id)
            .ok_or_else(|| format!("unknown PDF form field {id:?}"))
    }

    pub(super) fn effective_field<'a>(
        &'a self,
        pdf: &Pdf,
        source: &super::Source,
        id: &str,
    ) -> Result<Cow<'a, Field>, String> {
        if let Some(field) = pdf.authored_fields.iter().find(|field| field.id == id) {
            return field.field(pdf, source).map(Cow::Owned);
        }
        self.field(id).map(Cow::Borrowed)
    }

    fn effective_fields<'a>(
        &'a self,
        pdf: &Pdf,
        source: &super::Source,
    ) -> Result<Vec<Cow<'a, Field>>, String> {
        self.fields
            .iter()
            .map(|field| Ok(Cow::Borrowed(field)))
            .chain(
                pdf.authored_fields
                    .iter()
                    .map(|field| field.field(pdf, source).map(Cow::Owned)),
            )
            .collect()
    }

    pub(super) fn widgets_on(&self, page: usize) -> impl Iterator<Item = PdfBox> + '_ {
        self.fields
            .iter()
            .flat_map(|field| &field.widgets)
            .filter(move |widget| widget.page == page)
            .map(|widget| widget.bounds)
    }

    pub(super) fn views(
        &self,
        pdf: &Pdf,
        source: &super::Source,
        page: Option<usize>,
    ) -> Result<Vec<Value>, String> {
        let mut fields = Vec::new();
        for field in self.effective_fields(pdf, source)? {
            let value = pdf.form_values.get(&field.id()).unwrap_or(&field.initial);
            let mut widgets = Vec::new();
            for widget in &field.widgets {
                if page.is_some_and(|only| only != widget.page) {
                    continue;
                }
                let Some((index, edit)) = pdf
                    .pages
                    .iter()
                    .enumerate()
                    .find(|(_, edit)| edit.id == widget.page)
                else {
                    continue;
                };
                let original = pdf.original_page(source, widget.page)?;
                let crop = edit.crop.unwrap_or(original.crop);
                widgets.push(json!({"page":super::page_id(widget.page),"position":index+1,
                    "bounds":original.crop.translate_crop_bounds(widget.bounds,crop),
                    "display_bounds":widget.bounds.transformed(original.crop.display_in(crop,edit.rotation)),
                    "visible":widget.visible(),"rotation":widget.rotation}));
            }
            if widgets.is_empty() {
                continue;
            }
            let (multiline, max_length) = match field.kind {
                FieldKind::Text { multiline, max_len } => (multiline, max_len),
                FieldKind::Checkbox { .. } => (false, None),
            };
            fields.push(
                json!({"id":field.id(),"name":field.name,"kind":field.kind.label(),"value":value,
                "read_only":field.read_only(),"required":field.flags&REQUIRED!=0,
                "multiline":multiline,"max_length":max_length,"widgets":widgets}),
            );
        }
        Ok(fields)
    }
}

fn checkbox_appearance(file: &File, id: usize) -> Result<&[u8], String> {
    let widget = file.dict(id)?;
    let ap = file
        .resolve(get(widget, b"AP").ok_or("PDF checkbox has no appearance states")?)?
        .dict()
        .ok_or("invalid PDF checkbox appearance")?;
    let normal = file
        .resolve(get(ap, b"N").ok_or("PDF checkbox has no normal appearance")?)?
        .dict()
        .ok_or("invalid PDF checkbox state dictionary")?;
    if normal.len() != 2 || get(normal, b"Off").is_none() {
        return Err("PDF checkbox requires one checked state and one Off state".into());
    }
    for item in normal.values() {
        let id = item
            .reference()
            .ok_or("PDF checkbox appearance state must be a stream")?;
        if file.object(id)?.stream.is_none() {
            return Err("invalid PDF checkbox appearance stream".into());
        }
    }
    Ok(normal
        .keys()
        .find(|name| name.as_slice() != b"Off")
        .unwrap())
}

fn decode(file: &File, kind: &FieldKind, item: &Object) -> Result<PdfFieldValue, String> {
    let value = file.resolve(item)?;
    match kind {
        FieldKind::Text { .. } => pages::decode_string(
            value
                .string()
                .ok_or("PDF text field requires a text value")?,
        )
        .map(PdfFieldValue::Text),
        FieldKind::Checkbox { on } => {
            let name = value
                .name()
                .ok_or("PDF checkbox requires a named appearance value")?;
            if name == b"Off" {
                Ok(PdfFieldValue::Checked(false))
            } else if name == on {
                Ok(PdfFieldValue::Checked(true))
            } else {
                Err("PDF checkbox value has no matching appearance state".into())
            }
        }
    }
}

impl Field {
    pub(super) fn id(&self) -> String {
        self.authored_id
            .clone()
            .unwrap_or_else(|| format!("field-{}", self.object))
    }
    pub(super) fn read_only(&self) -> bool {
        self.flags & READ_ONLY != 0
    }
    pub(super) fn validate(&self, value: &PdfFieldValue) -> Result<(), String> {
        match (&self.kind, value) {
            (FieldKind::Checkbox { .. }, PdfFieldValue::Checked(_)) => Ok(()),
            (FieldKind::Text { multiline, max_len }, PdfFieldValue::Text(value)) => {
                if value.len() > PDF_MAX_FIELD_BYTES
                    || max_len.is_some_and(|max| value.chars().count() > max)
                {
                    return Err("PDF form text exceeds the field length limit".into());
                }
                if (!*multiline && value.contains(['\r', '\n'])) || win_ansi(value).is_none() {
                    return Err(
                        "PDF form text needs WinAnsi characters and permitted line breaks".into(),
                    );
                }
                Ok(())
            }
            _ => Err("PDF form value type does not match the field".into()),
        }
    }
}

impl Widget {
    pub(super) fn visible(&self) -> bool {
        self.flags & (1 | 2 | 32) == 0
    }
}

pub(super) fn win_ansi(value: &str) -> Option<Vec<u8>> {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_graphic() || matches!(ch, ' ' | '\n' | '\r' | '\t') {
                return Some(ch as u8);
            }
            (0x80..=u8::MAX).find(|byte| super::text::win_ansi(*byte) == ch && ch != '�')
        })
        .collect()
}

pub(super) fn hex_name(name: &[u8]) -> String {
    let mut text = String::new();
    Object::Name(name.to_vec()).write(&mut text);
    text
}

pub(super) fn string(value: &str) -> String {
    pages::encode_string(value)
}

pub(super) struct Exported {
    pub(super) form: Option<usize>,
    pub(super) widgets: BTreeMap<usize, Vec<usize>>,
}

pub(super) fn write(
    pdf: &Pdf,
    source: &super::Source,
    output: &mut crate::pdf_file::File,
    page_objects: &BTreeMap<usize, usize>,
) -> Result<Exported, String> {
    use std::fmt::Write;

    let failed = |error| format!("could not write PDF form: {error}");
    let mut exported = Exported {
        form: None,
        widgets: BTreeMap::new(),
    };
    let effective = source.form.effective_fields(pdf, source)?;
    let font = effective
        .iter()
        .any(|field| {
            field
                .widgets
                .iter()
                .any(|widget| pdf.pages.iter().any(|page| page.id == widget.page))
        })
        .then(|| output.reserve());
    let Some(font) = font else {
        return Ok(exported);
    };
    output
        .object(
            font,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        )
        .map_err(failed)?;
    let mut fields = String::new();
    for field in effective {
        let active = field
            .widgets
            .iter()
            .filter(|widget| pdf.pages.iter().any(|page| page.id == widget.page))
            .collect::<Vec<_>>();
        if active.is_empty() {
            continue;
        }
        let id = output.reserve();
        let value = pdf.form_values.get(&field.id()).unwrap_or(&field.initial);
        let mut kids = String::new();
        for widget in active {
            let widget_id = output.reserve();
            let crop = pdf.original_page(source, widget.page)?.crop;
            let rect = crop.pdf_bounds(widget.bounds);
            let normal = match (&field.kind, value) {
                (FieldKind::Text { multiline, .. }, PdfFieldValue::Text(text)) => {
                    let graphic = text_graphic(widget.bounds, text, *multiline)?;
                    let appearance = output.reserve();
                    write_graphic(output, appearance, widget.bounds, &graphic, Some(font))
                        .map_err(failed)?;
                    format!("/AP << /N {appearance} 0 R >>")
                }
                (FieldKind::Checkbox { on }, PdfFieldValue::Checked(checked)) => {
                    let off = output.reserve();
                    let yes = output.reserve();
                    write_graphic(
                        output,
                        off,
                        widget.bounds,
                        &check_graphic(widget.bounds, false),
                        None,
                    )
                    .map_err(failed)?;
                    write_graphic(
                        output,
                        yes,
                        widget.bounds,
                        &check_graphic(widget.bounds, true),
                        None,
                    )
                    .map_err(failed)?;
                    let on = hex_name(on);
                    let state = if *checked { on.as_str() } else { "/Off" };
                    format!("/AP << /N << /Off {off} 0 R {on} {yes} 0 R >> >> /AS {state}")
                }
                _ => return Err("PDF form value type does not match the field".into()),
            };
            let [x0, y0, x1, y1] = rect.0;
            output.object(widget_id,format!(
                "<< /Type /Annot /Subtype /Widget /Parent {id} 0 R /P {} 0 R /Rect [{x0} {y0} {x1} {y1}] /F {} {normal} >>",
                page_objects[&widget.page],widget.flags,
            )).map_err(failed)?;
            exported
                .widgets
                .entry(widget.page)
                .or_default()
                .push(widget_id);
            write!(kids, "{widget_id} 0 R ").unwrap();
        }
        let mut encoded = format!(
            "<< /FT /{} /T {} /Ff {} /Kids [{kids}] /V {}",
            match field.kind {
                FieldKind::Text { .. } => "Tx",
                FieldKind::Checkbox { .. } => "Btn",
            },
            string(&field.name),
            field.flags,
            write_value(&field.kind, value)?
        );
        if let Some(default) = &field.default {
            write!(encoded, " /DV {}", write_value(&field.kind, default)?).unwrap();
        }
        if let FieldKind::Text { max_len, .. } = field.kind {
            encoded.push_str(" /DA (/LirisForm 10 Tf 0 g)");
            if let Some(length) = max_len {
                write!(encoded, " /MaxLen {length}").unwrap();
            }
        }
        encoded.push_str(" >>");
        output.object(id, encoded).map_err(failed)?;
        write!(fields, "{id} 0 R ").unwrap();
    }
    let form_id = output.reserve();
    output.object(form_id,format!(
        "<< /Fields [{fields}] /NeedAppearances false /DR << /Font << /LirisForm {font} 0 R >> >> /DA (/LirisForm 10 Tf 0 g) >>"
    )).map_err(failed)?;
    exported.form = Some(form_id);
    Ok(exported)
}

fn write_value(kind: &FieldKind, value: &PdfFieldValue) -> Result<String, String> {
    match (kind, value) {
        (FieldKind::Text { .. }, PdfFieldValue::Text(value)) => Ok(string(value)),
        (FieldKind::Checkbox { on }, PdfFieldValue::Checked(true)) => Ok(hex_name(on)),
        (FieldKind::Checkbox { .. }, PdfFieldValue::Checked(false)) => Ok("/Off".to_owned()),
        _ => Err("PDF form value type does not match the field".into()),
    }
}

fn write_graphic(
    output: &mut crate::pdf_file::File,
    id: usize,
    bounds: PdfBox,
    graphic: &str,
    font: Option<usize>,
) -> std::io::Result<()> {
    let resources = font.map_or_else(String::new, |font| {
        format!(" /Resources << /Font << /LirisForm {font} 0 R >> >>")
    });
    let (width, height) = (bounds.width(), bounds.height());
    let stream = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 {width} {height}]{resources} /Length {} >>\nstream\n{graphic}\nendstream",
        graphic.len()
    );
    output.raw_object(id, stream.as_bytes())
}

fn check_graphic(bounds: PdfBox, checked: bool) -> String {
    let (w, h) = (bounds.width(), bounds.height());
    let line = (w.min(h) * 0.06).min(0.7);
    let mut graphic = format!(
        "q 1 g 0 0 {w} {h} re f 0.2 G {line} w {line} {line} {} {} re S",
        w - 2.0 * line,
        h - 2.0 * line,
    );
    if checked {
        use std::fmt::Write;
        write!(
            graphic,
            " 0 G {} w {} {} m {} {} l {} {} l S",
            w.min(h) * 0.12,
            w * 0.2,
            h * 0.54,
            w * 0.43,
            h * 0.28,
            w * 0.8,
            h * 0.77
        )
        .unwrap();
    }
    graphic.push_str(" Q");
    graphic
}

fn text_graphic(bounds: PdfBox, value: &str, multiline: bool) -> Result<String, String> {
    use std::fmt::Write;
    let (w, h) = (bounds.width(), bounds.height());
    let pad = (w.min(h) * 0.1).min(2.0);
    let lines = if multiline {
        value.lines().collect::<Vec<_>>()
    } else {
        vec![value]
    };
    let max_line = lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
        .max(1);
    let size = 11.0_f64
        .min(h * 0.72)
        .min((w - 2.0 * pad) / (max_line as f64 * 0.8));
    let mut graphic = format!(
        "q 1 g 0 0 {w} {h} re f 0.30 G 0.6 w 0.3 0.3 {} {} re S 0 0 {w} {h} re W n 0 g BT /LirisForm {size} Tf",
        (w - 0.6).max(0.0),
        (h - 0.6).max(0.0),
    );
    for (index, line) in lines.into_iter().enumerate() {
        let y = if multiline {
            h - pad - size * (index as f64 * 1.2 + 0.8)
        } else {
            h * 0.5 - size * 0.32
        };
        let data = win_ansi(line).ok_or("unsupported PDF form text appearance")?;
        write!(graphic, " 1 0 0 1 {pad} {y} Tm ").unwrap();
        parse::write_hex(&mut graphic, &data);
        graphic.push_str(" Tj");
    }
    graphic.push_str(" ET Q");
    Ok(graphic)
}
