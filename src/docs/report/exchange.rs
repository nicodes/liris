use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    io::{Cursor, Read, Write},
};

use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::{Docs, Document, Paragraph, Report, ReportReferenceFormat, ReportSection};

mod docx;
mod import;
mod legacy_doc;
mod odt;
mod rtf;

const PART_MAX_BYTES: usize = 8 * 1024 * 1024;
const PACKAGE_MAX_BYTES: usize = 32 * 1024 * 1024;
const PART_MAX_NODES: u32 = 300_000;
const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

pub(in crate::docs) use docx::{read_docx, write_docx};

impl Document {
    /// Imports an editable, static subset of OpenDocument Text.
    pub fn from_odt(bytes: &[u8]) -> Result<Self, String> {
        let docs = odt::read(bytes)?;
        let mut document = Self::new_docs()?;
        document.docs = Some(docs);
        Ok(document)
    }

    /// Imports the main text story of a supported Word 97–2003 binary DOC.
    pub fn from_legacy_doc(bytes: &[u8]) -> Result<Self, String> {
        let mut document = Self::new_docs()?;
        document.docs = Some(legacy_doc::read(bytes)?);
        Ok(document)
    }

    /// Imports editable RTF text and supported direct marks.
    pub fn from_rtf(bytes: &[u8]) -> Result<Self, String> {
        let mut document = Self::new_docs()?;
        document.docs = Some(rtf::read(bytes)?);
        Ok(document)
    }

    /// Writes RTF text with supported direct marks.
    pub fn export_rtf(&self) -> Result<Vec<u8>, String> {
        rtf::write(self.docs()?)
    }

    /// Writes native paragraphs and supported report structures as an ODT package.
    pub fn export_odt(&self) -> Result<Vec<u8>, String> {
        let docs = self.docs()?;
        if docs
            .report
            .as_ref()
            .is_some_and(|report| report.contents.is_some())
        {
            return Err("ODT export cannot preserve a live report table of contents. Export the report PDF or remove the table of contents first.".into());
        }
        if docs
            .report
            .as_ref()
            .is_some_and(|report| !report.notes.is_empty())
        {
            return Err("ODT export cannot preserve report notes. Use DOCX for editable notes or export the report PDF.".into());
        }
        odt::write(docs)
    }
}

struct ReportSource<'a> {
    report: &'a Report,
    sections: Vec<(&'a str, &'a ReportSection)>,
    paragraph_marks: BTreeMap<&'a str, String>,
    table_marks: BTreeMap<&'a str, String>,
    reference_values: BTreeMap<String, super::ReportResolution>,
    contents: Option<super::ContentsRead>,
    index: Option<super::IndexRead>,
}

impl<'a> ReportSource<'a> {
    fn new(docs: &'a Docs, index_fields: bool) -> Result<Self, String> {
        let report = docs.report()?;
        if !index_fields && (report.index.is_some() || !report.index_marks.is_empty()) {
            return Err("editable DOCX and ODT cannot preserve the live report index or its marks. Keep the native report or export a print PDF.".into());
        }
        if index_fields && report.index.is_none() && report.index_marks.is_empty() {
            return Err("The report has no saved index or index marks to exchange".into());
        }
        if !report.source_registry.is_empty() {
            return Err("editable DOCX and ODT cannot preserve the source registry, live citations or bibliography. Export a print PDF instead.".into());
        }
        if !docs.review.is_empty() {
            return Err("editable report exchange requires resolving review changes and comments before export".into());
        }
        if docs.paragraphs.is_empty() {
            return Err("an editable report export needs a saved paragraph".into());
        }
        if report
            .references
            .values()
            .any(|reference| matches!(reference.format, ReportReferenceFormat::Number))
        {
            return Err("editable report exchange supports page and text references. Remove table ordinal references first or export a PDF.".into());
        }
        let mut sections = vec![("main", &report.sections["main"])];
        for paragraph in &docs.paragraphs {
            if let Some((id, section)) = report
                .sections
                .iter()
                .find(|(_, section)| section.start.as_deref() == Some(&paragraph.id))
            {
                if sections.len() == 1 && paragraph.id == docs.paragraphs[0].id {
                    return Err(
                        "editable report exchange requires a paragraph in the main section".into(),
                    );
                }
                sections.push((id, section));
            }
        }
        if report.sections.values().any(|section| {
            matches!(section.numbering, super::ReportNumbering::None)
                && (section.header.contains("{page}") || section.footer.contains("{page}"))
        }) {
            return Err("editable report exchange cannot put a page field in a section with hidden page labels".into());
        }
        let resolved = if report.references.is_empty() && report.contents.is_none() && !index_fields
        {
            None
        } else {
            Some(super::layout::paginate(report, &docs.paragraphs)?.read(report, None)?)
        };
        let (reference_values, contents, index) = resolved
            .map(|report| (report.references, report.contents, report.index))
            .unwrap_or_default();
        let paragraph_marks = docs
            .paragraphs
            .iter()
            .enumerate()
            .map(|(index, item)| (item.id.as_str(), format!("LirisP{}", index + 1)))
            .collect();
        let table_marks = report
            .table_order
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), format!("LirisT{}", index + 1)))
            .collect();
        Ok(Self {
            report,
            sections,
            paragraph_marks,
            table_marks,
            reference_values,
            contents,
            index,
        })
    }

    fn anchor(&self, paragraph: &Paragraph) -> &str {
        &self.paragraph_marks[paragraph.id.as_str()]
    }

    fn style(&self, paragraph: &Paragraph) -> Option<&str> {
        self.report
            .assignments
            .get(&paragraph.id)
            .map(String::as_str)
    }

    fn references<'b>(
        &'b self,
        paragraph: &'b Paragraph,
    ) -> impl Iterator<Item = (&'b super::ReportReference, &'b str, &'b str)> {
        self.report.reference_order.iter().filter_map(move |id| {
            let reference = &self.report.references[id];
            if reference.paragraph != paragraph.id {
                return None;
            }
            let target = if reference.table {
                &self.table_marks[reference.target.as_str()]
            } else {
                &self.paragraph_marks[reference.target.as_str()]
            };
            let value = &self.reference_values[id].text;
            let content = &value[reference.prefix.len()..value.len() - reference.suffix.len()];
            Some((reference, target.as_str(), content))
        })
    }
}

fn style_id(id: &str) -> String {
    let mut key = String::from("LirisS");
    for byte in id.bytes() {
        let _ = write!(key, "{byte:02X}");
    }
    key
}

fn decode_style_id(key: &str) -> Option<String> {
    let bytes = key.strip_prefix("LirisS")?.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let decoded = bytes
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let id = String::from_utf8(decoded).ok()?;
    crate::valid_layer_id(&id).then_some(id)
}

fn text(value: &str) -> Result<String, String> {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\u{fffe}' | '\u{ffff}' => {
                return Err("document text contains a character unsupported in XML".into());
            }
            _ => escaped.push(ch),
        }
    }
    Ok(escaped)
}

fn xml(source: &str) -> Result<roxmltree::Document<'_>, String> {
    roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: PART_MAX_NODES,
            ..Default::default()
        },
    )
    .map_err(|error| format!("invalid interchange XML: {error}"))
}

fn package(
    parts: impl IntoIterator<Item = (String, String)>,
    mimetype: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    if let Some(mime) = mimetype {
        zip.start_file(
            "mimetype",
            options.compression_method(CompressionMethod::Stored),
        )
        .map_err(zip_error)?;
        zip.write_all(mime.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let mut total = 0;
    for (name, content) in parts {
        total += content.len();
        if content.len() > PART_MAX_BYTES || total > PACKAGE_MAX_BYTES {
            return Err("editable report export exceeds the interchange XML size limit".into());
        }
        zip.start_file(
            name,
            options.compression_method(CompressionMethod::Deflated),
        )
        .map_err(zip_error)?;
        zip.write_all(content.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let data = zip.finish().map_err(zip_error)?.into_inner();
    if data.len() > super::super::DOCX_IMPORT_MAX_BYTES {
        return Err("editable report export exceeds the interchange file size limit".into());
    }
    Ok(data)
}

struct Archive<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Archive<'a> {
    fn read(bytes: &'a [u8], allowed: impl Fn(&str) -> bool) -> Result<Self, String> {
        if bytes.len() > super::super::DOCX_IMPORT_MAX_BYTES {
            return Err("interchange package exceeds 16 MiB".into());
        }
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if zip.len() > 512 {
            return Err("interchange package exceeds 512 entries".into());
        }
        zip.validate_header_consistency().map_err(zip_error)?;
        let mut names = HashSet::new();
        let mut size = 0;
        for index in 0..zip.len() {
            let entry = zip.by_index_raw(index).map_err(zip_error)?;
            let name = entry.name().map_err(zip_error)?;
            if entry.name_raw() != name.as_bytes()
                || !allowed(&name)
                || entry.encrypted()
                || entry.is_symlink()
                || !matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
                || !names.insert(name.to_ascii_lowercase())
            {
                return Err(format!(
                    "invalid or unsupported interchange archive entry {name:?}"
                ));
            }
            size += entry.size().min(PACKAGE_MAX_BYTES as u64 + 1);
            if size > PACKAGE_MAX_BYTES as u64 {
                return Err("interchange package exceeds the expanded size limit".into());
            }
        }
        Ok(Self(zip))
    }

    fn contains(&self, name: &str) -> bool {
        self.0.index_for_name(name).is_some()
    }

    fn part(&mut self, name: &str) -> Result<String, String> {
        let entry = self.0.by_name(name).map_err(zip_error)?;
        let size = entry.size() as usize;
        if entry.is_dir() || size > PART_MAX_BYTES {
            return Err(format!("invalid or oversized interchange part {name:?}"));
        }
        let mut text = String::with_capacity(size);
        entry
            .take((PART_MAX_BYTES + 1) as u64)
            .read_to_string(&mut text)
            .map_err(|error| format!("cannot read interchange part {name:?}: {error}"))?;
        if text.len() != size {
            return Err(format!(
                "interchange part {name:?} has an invalid expanded size"
            ));
        }
        Ok(text)
    }
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("invalid interchange ZIP: {error}")
}

#[cfg(test)]
mod tests;
