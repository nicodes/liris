//! Persist new widget definitions separately from the immutable source PDF.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Field, FieldKind, PDF_MAX_FIELD_WIDGETS, PDF_MAX_FIELDS, PdfFieldValue, Widget};
use crate::{
    Document,
    docs::pdf::{Pdf, PdfBox, Source, display, valid_id},
};

const MIN_WIDGET_POINTS: f64 = 4.0;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Text,
    Checkbox,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddField {
    pub(crate) id: String,
    page: String,
    name: String,
    field_type: Kind,
    bounds: [f64; 4],
    #[serde(default)]
    multiline: bool,
    #[serde(default, deserialize_with = "crate::present")]
    value: Option<PdfFieldValue>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::pdf) struct AuthoredField {
    pub(in crate::docs::pdf) id: String,
    pub(in crate::docs::pdf) page: usize,
    name: String,
    field_type: Kind,
    #[serde(default, skip_serializing_if = "crate::docs::pdf::is_false")]
    multiline: bool,
    /// Absolute unrotated PDF media coordinates.
    pub(in crate::docs::pdf) bounds: PdfBox,
    initial: PdfFieldValue,
}

impl AuthoredField {
    pub(super) fn field(&self, pdf: &Pdf, source: &Source) -> Result<Field, String> {
        let (original, _) = pdf.crop_geometry(source, self.page)?;
        Ok(Field {
            object: 0,
            authored_id: Some(self.id.clone()),
            name: self.name.clone(),
            kind: match self.field_type {
                Kind::Text => FieldKind::Text {
                    multiline: self.multiline,
                    max_len: None,
                },
                Kind::Checkbox => FieldKind::Checkbox {
                    on: b"Yes".to_vec(),
                },
            },
            flags: if self.multiline { super::MULTILINE } else { 0 },
            widgets: vec![Widget {
                object: 0,
                page: self.page,
                bounds: original.source_bounds(self.bounds),
                flags: 4,
                rotation: 0,
            }],
            initial: self.initial.clone(),
            default: Some(self.initial.clone()),
        })
    }

    fn validate(&self, pdf: &Pdf, source: &Source) -> Result<PdfBox, String> {
        if !valid_id(&self.id) || self.id.starts_with("field-") {
            return Err(
                "New PDF field IDs need a valid unique ID without the reserved field- prefix"
                    .into(),
            );
        }
        if self.name.is_empty()
            || self.name.trim() != self.name
            || self.name.len() > 256
            || self.name.contains('.')
            || self.name.chars().any(char::is_control)
        {
            return Err("PDF field names need 1–256 UTF-8 bytes without periods, controls or surrounding whitespace".into());
        }
        if self.multiline && !matches!(self.field_type, Kind::Text) {
            return Err("Multiline is only available for a text field".into());
        }
        if self.bounds.width() < MIN_WIDGET_POINTS || self.bounds.height() < MIN_WIDGET_POINTS {
            return Err("PDF form widgets need at least 4 points in both dimensions".into());
        }
        let (_, crop) = pdf.crop_geometry(source, self.page)?;
        crop.source_bounds(self.bounds).verify_within(crop)?;
        let field = self.field(pdf, source)?;
        field.validate(&self.initial)?;
        Ok(field.widgets[0].bounds)
    }
}

impl Pdf {
    pub(in crate::docs::pdf) fn validate_authored_fields(
        &self,
        source: &Source,
    ) -> Result<(), String> {
        if self.authored_fields.is_empty() {
            return Ok(());
        }
        if !self.redactions.is_empty() {
            return Err(
                "Review or remove pending redactions before authoring PDF form fields".into(),
            );
        }
        if source.form.fields.len() + self.authored_fields.len() > PDF_MAX_FIELDS
            || source
                .form
                .fields
                .iter()
                .map(|field| field.widgets.len())
                .sum::<usize>()
                + self.authored_fields.len()
                > PDF_MAX_FIELD_WIDGETS
        {
            return Err("PDF form field or widget limit reached".into());
        }
        let mut names = source
            .form
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let mut ids = std::collections::BTreeSet::new();
        for (index, field) in self.authored_fields.iter().enumerate() {
            let bounds = field.validate(self, source)?;
            if !ids.insert(field.id.as_str()) || !names.insert(field.name.as_str()) {
                return Err("PDF form field names and IDs must be unique".into());
            }
            if source
                .form
                .widgets_on(field.page)
                .any(|existing| overlap(existing, bounds))
                || self.authored_fields[..index].iter().any(|existing| {
                    existing.page == field.page && overlap(existing.bounds, field.bounds)
                })
            {
                return Err("New PDF form widgets cannot overlap another widget".into());
            }
        }
        Ok(())
    }

    fn prepare_field(&self, source: &Source, request: AddField) -> Result<AuthoredField, String> {
        let page = &self.pages[self.position(&request.page)?];
        let (_, crop) = self.crop_geometry(source, page.id)?;
        let [a, b, c, d, e, f] = display(crop, page.rotation);
        let inverse = [a, c, b, d, -(a * e + b * f), -(c * e + d * f)];
        let local = PdfBox::checked(request.bounds)?.transformed(inverse);
        let initial = request.value.unwrap_or_else(|| match request.field_type {
            Kind::Text => PdfFieldValue::Text(String::new()),
            Kind::Checkbox => PdfFieldValue::Checked(false),
        });
        let field = AuthoredField {
            id: request.id,
            page: page.id,
            name: request.name,
            field_type: request.field_type,
            multiline: request.multiline,
            bounds: crop.pdf_bounds(local),
            initial,
        };
        Ok(field)
    }

    pub(in crate::docs::pdf) fn add_authored_field(
        &mut self,
        source: &Source,
        request: AddField,
    ) -> Result<(), String> {
        let field = self.prepare_field(source, request)?;
        self.authored_fields.push(field);
        if let Err(error) = self.validate_authored_fields(source) {
            self.authored_fields.pop();
            return Err(error);
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn preview_pdf_field(&self, request: &AddField) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        let mut candidate = pdf.clone();
        let id = request.id.clone();
        candidate.add_authored_field(source, request.clone())?;
        let fields = source.form.views(&candidate, source, None)?;
        fields
            .into_iter()
            .find(|field| field["id"] == id)
            .ok_or_else(|| "The new PDF field is not attached to an active page".into())
    }
}

fn overlap(a: PdfBox, b: PdfBox) -> bool {
    let [a0, b0, a1, b1] = a.0;
    let [c0, d0, c1, d1] = b.0;
    a0 < c1 && c0 < a1 && b0 < d1 && d0 < b1
}
