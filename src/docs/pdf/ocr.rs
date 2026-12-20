use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    process::Command,
    sync::Arc,
};

use kurbo::Affine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Pdf, PdfBox, Source, display, page_id, redaction, text};
use crate::codecs::process::{Scratch, executable};

pub const PDF_OCR_DEFAULT_DPI: u32 = 144;
const MAX_DPI: u32 = 240;
const MAX_WORDS: usize = 1600;
const MAX_DOCUMENT_WORDS: usize = 8000;
const MAX_WORD_BYTES: usize = 256;
const MAX_TSV_BYTES: u64 = 2_000_000;
const TSV_HEADER: &str =
    "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layer {
    pub(super) rotation: i32,
    language: String,
    dpi: u32,
    pub(super) words: Vec<Word>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Word {
    id: usize,
    pub(super) line: [u32; 3],
    pub(super) bounds: PdfBox,
    confidence: f64,
    pub(super) text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    reviewed: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// OCR output prepared against one page of one project snapshot.
pub struct PreparedPdfOcr {
    asset: String,
    page: usize,
    layer: Layer,
}

fn valid_language(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value != "osd"
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn valid_word(value: &str) -> bool {
    value.len() <= MAX_WORD_BYTES && value.trim() == value && !value.chars().any(char::is_control)
}

fn run(
    scratch: &Scratch,
    cmd: &mut Command,
    basename: &str,
    cap: u64,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<String, String> {
    let output = scratch.path(basename);
    // Local diagnostics can include executable and model paths.
    scratch
        .run(
            cmd.env("OMP_THREAD_LIMIT", "1"),
            Some((&output, cap)),
            None,
            cancelled,
        )
        .map_err(|reason| {
            if reason.contains("operation cancelled") {
                "PDF OCR cancelled"
            } else if reason.contains("exceeded its byte limit") {
                "PDF OCR exceeded its output limit"
            } else if reason.contains("timed out") {
                "PDF OCR timed out"
            } else {
                "Local Tesseract failed. Check the installed engine and language data."
            }
            .to_owned()
        })?;
    fs::read_to_string(output).map_err(|_| "PDF OCR output is missing or is not valid UTF-8".into())
}

fn languages(
    path: &std::path::Path,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<BTreeSet<String>, String> {
    let scratch = Scratch::new().map_err(|_| "Cannot allocate local PDF OCR scratch")?;
    let output = run(
        &scratch,
        Command::new(path).arg("--list-langs"),
        "languages.txt",
        32_768,
        cancelled,
    )?;
    let languages = output
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|code| valid_language(code))
        .map(str::to_owned)
        .take(256)
        .collect();
    Ok(languages)
}

/// Reports whether the host has an OCR engine and recognition models.
pub fn pdf_ocr_status() -> Value {
    let (languages, reason) = match executable("LIRIS_TESSERACT", "tesseract") {
        Some(path) => match languages(&path, &mut || false) {
            Ok(items) if !items.is_empty() => (items, None),
            Ok(items) => (items, Some("No local recognition models found")),
            Err(_) => (
                BTreeSet::new(),
                Some("Local Tesseract language discovery failed"),
            ),
        },
        None => (BTreeSet::new(), Some("Local Tesseract is unavailable")),
    };
    json!({"engine":"tesseract","available":reason.is_none(),"languages":languages,
        "reason":reason,"offline":true,"default_dpi":PDF_OCR_DEFAULT_DPI,"min_dpi":72,"max_dpi":MAX_DPI})
}

pub(super) fn overlaps(first: PdfBox, second: PdfBox) -> bool {
    let [a, b, c, d] = first.0;
    let [x, y, u, v] = second.0;
    a < u && x < c && b < v && y < d
}

fn parse_tsv(
    input: &str,
    raster: [u32; 2],
    crop: PdfBox,
    rotation: i32,
) -> Result<Vec<Word>, String> {
    let mut lines = input.lines();
    if lines.next() != Some(TSV_HEADER) {
        return Err("local OCR returned an unsupported TSV header".into());
    }
    let stage = crop.local().transformed(display(crop, rotation));
    let inverse = Affine::new(display(crop, rotation)).inverse().as_coeffs();
    let (sx, sy) = (
        stage.width() / f64::from(raster[0]),
        stage.height() / f64::from(raster[1]),
    );
    let mut words = Vec::new();
    for row in lines {
        let fields = row.splitn(12, '\t').collect::<Vec<_>>();
        if fields.len() != 12 {
            return Err("local OCR returned an invalid TSV row".into());
        }
        let value = fields[11].trim();
        if fields[0] != "5" || value.is_empty() {
            continue;
        }
        let coordinate = |index: usize| {
            fields[index]
                .parse::<u32>()
                .map_err(|_| "invalid OCR TSV geometry or line number")
        };
        let (x, y) = (coordinate(6)?, coordinate(7)?);
        let right = x
            .checked_add(coordinate(8)?)
            .filter(|r| x < *r && *r <= raster[0])
            .ok_or("OCR word exceeds the raster width")?;
        let bottom = y
            .checked_add(coordinate(9)?)
            .filter(|b| y < *b && *b <= raster[1])
            .ok_or("OCR word exceeds the raster height")?;
        let bounds = PdfBox::checked([
            f64::from(x) * sx,
            f64::from(y) * sy,
            f64::from(right) * sx,
            f64::from(bottom) * sy,
        ])?
        .transformed(inverse);
        bounds.verify_within(crop)?;
        let confidence = fields[10]
            .parse::<f64>()
            .ok()
            .filter(|score| (0.0..=100.0).contains(score))
            .ok_or("invalid OCR confidence")?;
        if !valid_word(value) || words.len() == MAX_WORDS {
            return Err("PDF OCR exceeds its review word or text limit".into());
        }
        words.push(Word {
            id: words.len() + 1,
            line: [coordinate(2)?, coordinate(3)?, coordinate(4)?],
            bounds,
            confidence,
            text: value.into(),
            reviewed: false,
        });
    }
    Ok(words)
}

pub(super) fn validate(pdf: &Pdf, source: &Source) -> Result<(), String> {
    let mut count = 0;
    for (page, layer) in &pdf.ocr {
        let crop = pdf.page(source, *page)?.crop;
        count += layer.words.len();
        if !pdf.pages.iter().any(|edit| edit.id == *page)
            || !matches!(layer.rotation, 0 | 90 | 180 | 270)
            || !(72..=MAX_DPI).contains(&layer.dpi)
            || !valid_language(&layer.language)
            || layer.words.len() > MAX_WORDS
            || count > MAX_DOCUMENT_WORDS
        {
            return Err("invalid PDF OCR page or limit exceeded".into());
        }
        let mut previous = 0;
        for word in &layer.words {
            word.bounds.verify_within(crop)?;
            if word.id <= previous
                || word.id > MAX_WORDS
                || !valid_word(&word.text)
                || word.text.is_empty()
                || !(0.0..=100.0).contains(&word.confidence)
                || pdf
                    .redactions
                    .iter()
                    .any(|mark| mark.page == *page && overlaps(mark.bounds, word.bounds))
            {
                return Err("invalid or redacted PDF OCR word".into());
            }
            previous = word.id;
        }
    }
    Ok(())
}

pub(super) fn correct(
    layer: Option<&mut Layer>,
    id: usize,
    value: String,
) -> Result<Option<PdfBox>, String> {
    if !valid_word(&value) {
        return Err("PDF OCR correction requires trimmed text of at most 256 bytes".into());
    }
    let layer = layer.ok_or("PDF page has no OCR layer")?;
    let index = layer
        .words
        .iter()
        .position(|word| word.id == id)
        .ok_or("unknown PDF OCR word")?;
    let changed = (layer.words[index].text != value).then_some(layer.words[index].bounds);
    if value.is_empty() {
        layer.words.remove(index);
    } else {
        layer.words[index].text = value;
        layer.words[index].reviewed = true;
    }
    Ok(changed)
}

pub(super) fn find(layer: &Layer, query: &str) -> Vec<(PdfBox, String)> {
    let contiguous = layer
        .words
        .chunk_by(|previous, next| previous.id + 1 == next.id);
    contiguous
        .flat_map(|words| {
            text::find_ocr(
                words.iter().map(|word| (word.text.as_str(), word.bounds)),
                query,
            )
        })
        .take(4096)
        .collect()
}

impl crate::Document {
    /// Recognizes a sanitized raster of one page using a trusted host OCR tool.
    pub fn recognize_pdf(
        &self,
        page: &str,
        language: &str,
        dpi: u32,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<PreparedPdfOcr, String> {
        let (pdf, source) = self.pdf_work()?;
        let position = pdf.position(page)?;
        let edit = &pdf.pages[position];
        let original = edit.artwork(source)?;
        if !valid_language(language) || !(72..=MAX_DPI).contains(&dpi) {
            return Err(format!(
                "PDF OCR requires one language code and 72 to {MAX_DPI} dpi"
            ));
        }
        if pdf.ocr.contains_key(&edit.id) {
            return Err("PDF page already has an OCR layer. Undo recognition to repeat it.".into());
        }
        if !text::complete(&source.file, &original)?
            .text()
            .trim()
            .is_empty()
        {
            return Err("PDF page already contains searchable text".into());
        }
        let tool =
            executable("LIRIS_TESSERACT", "tesseract").ok_or("Local Tesseract is unavailable")?;
        if !languages(&tool, &mut cancelled)?.contains(language) {
            return Err("Requested PDF OCR language is not installed locally".into());
        }
        let (width, height, png) = redaction::ocr_raster(pdf, source, edit, position + 1, dpi)?;
        let scratch = Scratch::new().map_err(|_| "Cannot allocate local PDF OCR scratch")?;
        let image = scratch
            .write("page.png", &png)
            .map_err(|_| "Cannot write local PDF OCR raster")?;
        let output = run(
            &scratch,
            Command::new(tool)
                .args([image.as_os_str(), "stdout".as_ref()])
                .args([
                    "-l",
                    language,
                    "--dpi",
                    &dpi.to_string(),
                    "--psm",
                    "3",
                    "tsv",
                ]),
            "words.tsv",
            MAX_TSV_BYTES,
            &mut cancelled,
        )?;
        let mut words = parse_tsv(&output, [width, height], original.crop, edit.rotation)?;
        words.retain(|word| {
            !pdf.redactions
                .iter()
                .any(|mark| mark.page == edit.id && overlaps(mark.bounds, word.bounds))
        });
        if words.is_empty() {
            return Err("PDF OCR found no reviewable words".into());
        }
        Ok(PreparedPdfOcr {
            asset: pdf.asset.clone(),
            page: edit.id,
            layer: Layer {
                rotation: edit.rotation,
                language: language.into(),
                dpi,
                words,
            },
        })
    }

    pub(crate) fn install_pdf_ocr(&mut self, prepared: PreparedPdfOcr) -> Result<(), String> {
        let (current, source) = self.pdf_work()?;
        let edit = &current.pages[current.position(&page_id(prepared.page))?];
        if current.asset != prepared.asset
            || edit.rotation != prepared.layer.rotation
            || current.ocr.contains_key(&prepared.page)
        {
            return Err("PDF page changed while recognition was running".into());
        }
        let mut pdf = current.clone();
        pdf.ocr.insert(prepared.page, prepared.layer);
        validate(&pdf, source)?;
        self.pdf = Some(Arc::new(pdf));
        Ok(())
    }

    /// Returns saved recognition and source/display coordinates without an OCR engine.
    pub fn read_pdf_ocr(&self, page: &str) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        let edit = &pdf.pages[pdf.position(page)?];
        let matrix = display(edit.artwork(source)?.crop, edit.rotation);
        let mut output = json!({"page":page,"unit":"pt","coordinate_space":"unrotated_crop_top_left_y_down",
            "recognized":false,"words":[],"pending_low_confidence":0});
        if let Some(layer) = pdf.ocr.get(&edit.id) {
            output["recognized"] = json!(true);
            output["language"] = json!(layer.language);
            output["dpi"] = json!(layer.dpi);
            output["recognition_rotation"] = json!(layer.rotation);
            let mut low = 0;
            output["words"] = layer.words.iter().map(|word| {
                low += usize::from(!word.reviewed && word.confidence < 70.);
                json!({"id":word.id,"text":word.text,"line":word.line,"confidence":word.confidence,
                    "confidence_band":if word.confidence >= 90. { "high" } else if word.confidence >= 70. { "medium" } else { "low" },
                    "reviewed":word.reviewed,"bounds":word.bounds,"display_bounds":word.bounds.transformed(matrix)})
            }).collect();
            output["pending_low_confidence"] = json!(low);
        }
        Ok(output)
    }
}

pub(super) type Layers = BTreeMap<usize, Layer>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, PdfInput};

    fn scanned_page() -> Document {
        let mut file = crate::pdf_file::File::new(8_192, "generated OCR test page").unwrap();
        for _ in 0..4 {
            file.reserve();
        }
        file.object(1, "<< /Type /Catalog /Pages 2 0 R >>").unwrap();
        file.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
            .unwrap();
        file.object(3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 210 120] /CropBox [7 11 207 111] /Rotate 90 /Contents 4 0 R >>").unwrap();
        file.stream(4, b"q 0.3 0.5 0.6 rg 7 11 200 100 re f Q")
            .unwrap();
        Document::from_pdf(PdfInput::read(file.finish(1).unwrap()).unwrap()).unwrap()
    }

    fn recognized_words() -> String {
        format!(
            "{TSV_HEADER}\n5\t1\t1\t1\t1\t1\t20\t40\t40\t20\t55.4\tSable\n5\t1\t1\t1\t1\t2\t65\t40\t45\t20\t98.4\tstrata\n"
        )
    }

    #[test]
    fn tsv_bounds_are_validated_and_mapped_from_rotated_display() {
        let crop = PdfBox([7., 11., 207., 111.]);
        let words = parse_tsv(&recognized_words(), [200, 400], crop, 90).unwrap();
        assert_eq!(words[0].bounds, PdfBox([20., 70., 30., 90.]));
        assert_eq!(
            words[0].bounds.transformed(display(crop, 90)),
            PdfBox([10., 20., 30., 30.])
        );
        assert_eq!(words[1].id, 2);
        assert_eq!(words[1].confidence, 98.4);
        assert!(parse_tsv(&recognized_words(), [100, 400], crop, 90).is_err());
        assert!(
            parse_tsv(
                &recognized_words().replace("55.4", "NaN"),
                [200, 400],
                crop,
                90
            )
            .is_err()
        );
        assert!(parse_tsv("unknown header", [200, 400], crop, 90).is_err());
    }

    #[test]
    fn installing_ocr_after_an_edit_preserves_the_saved_history() {
        use crate::{EditBatch, ProjectEdit, ProjectFile, project::tests::TestDirectory};
        let dir = TestDirectory::new();
        let file = ProjectFile::new(dir.0.join("scan.json"));
        file.create(scanned_page()).unwrap();
        let batch = EditBatch::try_from(vec![
            json!({"op":"create","id":"mark","kind":"rectangle","x":2,"y":2,"width":12,"height":10,"fill":"#f3cc6e"})
        ]).unwrap();
        let saved = file.update(Some(0), ProjectEdit::Batch(batch)).unwrap();
        let prepared = PreparedPdfOcr {
            asset: saved.document.pdf_work().unwrap().0.asset.clone(),
            page: 3,
            layer: Layer {
                rotation: 90,
                language: "eng".into(),
                dpi: 144,
                words: parse_tsv(
                    &recognized_words(),
                    [200, 400],
                    PdfBox([7., 11., 207., 111.]),
                    90,
                )
                .unwrap(),
            },
        };
        file.update(Some(1), ProjectEdit::InstallPdfOcr(Box::new(prepared)))
            .unwrap();
        let history = file.revision_history(Some(2)).unwrap();
        assert_eq!(history.current, 2);
        assert_eq!(history.unidentified, 0);
        assert_eq!(history.entries.len(), 3);
        let recognized = || {
            file.read()
                .unwrap()
                .document
                .read_pdf_ocr("page-3")
                .unwrap()["recognized"]
                == true
        };
        assert!(recognized());
        file.update(Some(2), ProjectEdit::Undo).unwrap();
        assert!(!recognized());
        file.update(Some(3), ProjectEdit::Redo).unwrap();
        assert!(recognized());
        assert_eq!(file.revision_history(Some(4)).unwrap().current, 2);
    }

    #[test]
    fn visible_ocr_editing_search_and_pdf_export_omit_redacted_word_objects() {
        let mut document = scanned_page();
        let asset = document.pdf_work().unwrap().0.asset.clone();
        let words = parse_tsv(
            &recognized_words(),
            [200, 400],
            PdfBox([7., 11., 207., 111.]),
            90,
        )
        .unwrap();
        document
            .install_pdf_ocr(PreparedPdfOcr {
                asset,
                page: 3,
                layer: Layer {
                    rotation: 90,
                    language: "eng".into(),
                    dpi: 144,
                    words,
                },
            })
            .unwrap();
        assert_eq!(
            document.read_pdf_ocr("page-3").unwrap()["pending_low_confidence"],
            1
        );
        assert_eq!(
            document.search_pdf("sable strata", None).unwrap()["hits"][0]["recognized"],
            true
        );
        document.edit(&[
            json!({"op":"edit_pdf","edit":{"kind":"correct_ocr","page":"page-3","word":1,"text":"Cèdre"}}),
            json!({"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-3","degrees":90}}),
            json!({"op":"edit_pdf","edit":{"kind":"save_location","id":"sample","query":"Cèdre strata","hit":1}}),
        ]).unwrap();
        let report = document.read_pdf_ocr("page-3").unwrap();
        assert_eq!(report["pending_low_confidence"], 0);
        assert_eq!(
            report["words"][0]["display_bounds"],
            json!([170., 10., 180., 30.])
        );
        assert_eq!(report["words"][0]["reviewed"], true);
        let searchable = document.export_pdf_document().unwrap();
        let reopened = Document::from_pdf(PdfInput::read(searchable).unwrap()).unwrap();
        assert_eq!(
            reopened.search_pdf("Cèdre strata", None).unwrap()["hits"][0]["snippet"],
            "Cèdre strata"
        );
        assert_eq!(
            reopened.preview_pdf("page-3").unwrap(),
            document.preview_pdf("page-3").unwrap()
        );
        document
            .edit(&[
                json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"cover","page":"page-3",
            "bounds":[19.,69.,29.,89.]}}),
            ])
            .unwrap();
        assert_eq!(
            document.read_pdf_ocr("page-3").unwrap()["words"][0]["id"],
            2
        );
        assert_eq!(document.read_pdf(None).unwrap()["locations"], json!([]));
        assert_eq!(
            document.search_pdf("Cèdre", None).unwrap()["hits"],
            json!([])
        );
        assert!(document.export_pdf_document().is_err());
        let unredacted = Document::from_pdf(
            PdfInput::read(document.export_editable_pdf(true).unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(
            unredacted.search_pdf("Cèdre", None).unwrap()["hits"],
            json!([])
        );
        assert_eq!(
            unredacted.search_pdf("strata", None).unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let redacted = document.export_redacted_pdf(72).unwrap();
        assert!(!redacted.windows(11).any(|chunk| chunk == b"/ActualText"));
        let redacted = Document::from_pdf(PdfInput::read(redacted).unwrap()).unwrap();
        assert_eq!(
            redacted.search_pdf("strata", None).unwrap()["hits"],
            json!([])
        );
    }
}
