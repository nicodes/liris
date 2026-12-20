use std::{
    collections::HashSet,
    io::{Cursor, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{Pdf, Source, display, exchange, text};
use crate::{ProjectError, ProjectFile};

pub const BATES_MAX_DOCUMENTS: usize = 16;
const BATES_MAX_PAGES: usize = 256;
const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
const MARGIN: f64 = 12.0;
const FONT_SIZE: f64 = 10.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BatesSettings {
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    #[serde(default = "first_number")]
    pub start: u64,
    #[serde(default = "default_digits")]
    pub digits: u32,
}

fn first_number() -> u64 {
    1
}
fn default_digits() -> u32 {
    6
}

pub struct BatesInput {
    pub project: PathBuf,
    pub revision: u64,
    pub output: String,
}

#[derive(Serialize)]
pub struct BatesRange {
    pub output: String,
    pub revision: u64,
    pub pages: usize,
    pub first: u64,
    pub last: u64,
    pub first_label: String,
    pub last_label: String,
}

#[derive(Serialize)]
pub struct BatesPlan {
    pub settings: BatesSettings,
    pub documents: Vec<BatesRange>,
    pub pages: usize,
}

impl BatesSettings {
    fn validate(&self) -> Result<(), String> {
        if self.start == 0 || !(1..=12).contains(&self.digits) {
            return Err("Bates numbering requires a positive start and 1–12 digits".into());
        }
        if [&self.prefix, &self.suffix]
            .into_iter()
            .any(|text| text.len() > 32 || !text.bytes().all(|byte| (b' '..=b'~').contains(&byte)))
        {
            return Err(
                "Bates prefix and suffix each support up to 32 printable ASCII characters".into(),
            );
        }
        Ok(())
    }

    fn label(&self, number: u64) -> String {
        format!(
            "{}{number:0width$}{}",
            self.prefix,
            self.suffix,
            width = self.digits as usize
        )
    }
}

fn invalid(error: impl ToString) -> ProjectError {
    ProjectError::InvalidEdit(error.to_string())
}

fn input_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".pdf") else {
        return false;
    };
    let upper = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
    let base = upper.as_str();
    let reserved = matches!(base, "CON" | "PRN" | "AUX" | "NUL")
        || matches!(base.as_bytes(), [a,b,c,n] if (*a,*b,*c)==(b'C',b'O',b'M') && n.is_ascii_digit())
        || matches!(base.as_bytes(), [a,b,c,n] if (*a,*b,*c)==(b'L',b'P',b'T') && n.is_ascii_digit());
    stem.len() <= 80
        && !reserved
        && stem
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && stem
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn pinned(input: &BatesInput) -> Result<crate::Snapshot, ProjectError> {
    let saved = ProjectFile::new(&input.project).read()?;
    if saved.revision != input.revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        });
    }
    Ok(saved)
}

pub fn preview_bates_set(
    settings: &BatesSettings,
    inputs: &[BatesInput],
) -> Result<BatesPlan, ProjectError> {
    settings.validate().map_err(invalid)?;
    if !(2..=BATES_MAX_DOCUMENTS).contains(&inputs.len()) {
        return Err(invalid(format!(
            "Select 2–{BATES_MAX_DOCUMENTS} distinct PDF projects"
        )));
    }
    let mut projects = HashSet::new();
    let mut outputs = HashSet::new();
    #[cfg(unix)]
    let mut identities = HashSet::new();
    for input in inputs {
        let canonical = input.project.canonicalize().map_err(invalid)?;
        if !projects.insert(canonical.clone()) {
            return Err(invalid("Bates set contains the same PDF project twice"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let info = canonical.metadata().map_err(invalid)?;
            if !identities.insert((info.dev(), info.ino())) {
                return Err(invalid(
                    "Bates set contains two names for the same PDF project",
                ));
            }
        }
        if !input_name(&input.output) || !outputs.insert(input.output.to_ascii_lowercase()) {
            return Err(invalid(
                "Bates outputs must have distinct, portable .pdf basenames",
            ));
        }
    }

    let mut plan = BatesPlan {
        settings: settings.clone(),
        documents: Vec::new(),
        pages: 0,
    };
    let mut first = settings.start;
    for input in inputs {
        let saved = pinned(input)?;
        let (pdf, source) = saved.document.pdf_work().map_err(invalid)?;
        let pages = pdf.pages.len();
        if pages == 0 || plan.pages + pages > BATES_MAX_PAGES {
            return Err(invalid(format!(
                "Bates sets support up to {BATES_MAX_PAGES} pages in total and require a page in each input"
            )));
        }
        let last = first
            .checked_add(pages as u64 - 1)
            .filter(|last| *last < 10_u64.pow(settings.digits))
            .ok_or_else(|| invalid("The Bates range does not fit the selected padding width"))?;
        let label = settings.label(first);
        check_pages(pdf, source, label.len()).map_err(invalid)?;
        plan.documents.push(BatesRange {
            output: input.output.clone(),
            revision: input.revision,
            pages,
            first,
            last,
            first_label: label,
            last_label: settings.label(last),
        });
        plan.pages += pages;
        first = last + 1;
    }
    Ok(plan)
}

/// Writes one archive only after every numbered PDF has been produced.
pub fn export_bates_set(
    settings: &BatesSettings,
    inputs: &[BatesInput],
) -> Result<(BatesPlan, Vec<u8>), ProjectError> {
    let plan = preview_bates_set(settings, inputs)?;
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut bytes = 0;
    for (row, input) in plan.documents.iter().zip(inputs) {
        let saved = pinned(input)?;
        let (pdf, source) = saved.document.pdf_work().map_err(invalid)?;
        let labels: Vec<_> = (row.first..=row.last)
            .map(|number| settings.label(number))
            .collect();
        let stamped = exchange::write_numbered(pdf, source, &labels).map_err(invalid)?;
        bytes += stamped.len();
        if bytes > MAX_PACKAGE_BYTES - 64 * 1024 {
            return Err(ProjectError::OutputTooLarge);
        }
        archive.start_file(&row.output, options).map_err(invalid)?;
        archive.write_all(&stamped).map_err(invalid)?;
    }
    for input in inputs {
        pinned(input)?;
    }
    archive
        .start_file("manifest.json", options)
        .map_err(invalid)?;
    serde_json::to_writer_pretty(&mut archive, &plan).map_err(invalid)?;
    let bytes = archive.finish().map_err(invalid)?.into_inner();
    Ok((plan, bytes))
}

pub fn check_bates_destination(path: &Path) -> Result<(), ProjectError> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return Err(invalid("Bates set output requires a new .zip file"));
    }
    match path.symlink_metadata() {
        Ok(_) => return Err(ProjectError::AlreadyExists(path.to_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(invalid(error)),
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(invalid("Bates output needs an existing parent directory"));
    }
    Ok(())
}

pub fn write_bates_set(
    path: &Path,
    settings: &BatesSettings,
    inputs: &[BatesInput],
) -> Result<BatesPlan, ProjectError> {
    check_bates_destination(path)?;
    let (plan, bytes) = export_bates_set(settings, inputs)?;
    crate::project::store(path, &bytes, false)?;
    Ok(plan)
}

fn check_pages(pdf: &Pdf, source: &Source, characters: usize) -> Result<(), String> {
    if !pdf.redactions.is_empty() {
        return Err(
            "Pending redactions prevent Bates export; use a flattened redacted PDF as a new source"
                .into(),
        );
    }
    for item in &pdf.pages {
        let page = item.artwork(source)?;
        let bounds = page
            .crop
            .local()
            .transformed(display(page.crop, item.rotation));
        if bounds.width() < label_width(characters) + 2.0 * MARGIN
            || bounds.height() < 2.0 * MARGIN + FONT_SIZE
        {
            return Err("Bates label does not fit inside a page crop".into());
        }
        text::check_overlay_state(&source.file, &page)?;
    }
    Ok(())
}

fn label_width(characters: usize) -> f64 {
    characters as f64 * FONT_SIZE * 0.6
}

pub(super) fn paint(
    page: &super::pages::Page,
    rotation: i32,
    label: &str,
    font: &str,
    reset: bool,
) -> String {
    use kurbo::{Affine, Point};
    let transform = display(page.crop, rotation);
    let inverse = Affine::new(transform).inverse();
    let bounds = page.crop.local().transformed(transform);
    let [a, b, c, d, _, _] = inverse.as_coeffs();
    let point = inverse
        * Point::new(
            bounds.width() - MARGIN - label_width(label.len()),
            bounds.height() - MARGIN,
        );
    let x = page.crop.0[0] + point.x;
    let y = page.crop.0[3] - point.y;
    let hex = label
        .bytes()
        .map(|byte| format!("{byte:02X}"))
        .collect::<String>();
    let begin = if reset { "Q q" } else { "q" };
    let (b, c) = (-b, -c);
    format!(
        "{begin}\nn\n0 g 1 G 0.65 w\nBT /{font} {FONT_SIZE} Tf 2 Tr {a:.5} {b:.5} {c:.5} {d:.5} {x:.5} {y:.5} Tm <{hex}> Tj ET\nQ"
    )
}
