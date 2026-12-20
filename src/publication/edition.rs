use serde::Serialize;

use crate::{
    Document,
    png_render::{PngPlan, encode_png},
};

use super::{
    CSS_PX_PER_MM, Page, Publication, PublicationOverset, scene::PublicationScene, story::Flow,
};

mod epub;
mod pptx;

const MAX_PIXELS: u64 = 120_000_000;
const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublicationEditionFormat {
    #[default]
    Epub,
    FixedEpub,
    Pptx,
}

impl PublicationEditionFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "epub" => Ok(Self::Epub),
            "fixed-epub" => Ok(Self::FixedEpub),
            "pptx" => Ok(Self::Pptx),
            _ => Err("publication format must be epub, fixed-epub or pptx".into()),
        }
    }

    pub fn extension(self) -> &'static str {
        if self == Self::Pptx { "pptx" } else { "epub" }
    }

    pub fn mime(self) -> &'static str {
        if self == Self::Pptx {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        } else {
            "application/epub+zip"
        }
    }
}

#[derive(Clone, Debug)]
pub struct PublicationEditionOptions {
    pub format: PublicationEditionFormat,
    pub title: String,
    pub author: String,
    pub language: String,
    pub pages: Option<String>,
    pub allow_loss: bool,
}

impl Default for PublicationEditionOptions {
    fn default() -> Self {
        Self {
            format: PublicationEditionFormat::Epub,
            title: "Publication".into(),
            author: String::new(),
            language: "en".into(),
            pages: None,
            allow_loss: false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicationEditionReport {
    pub format: PublicationEditionFormat,
    pub pages: Vec<usize>,
    pub overset: PublicationOverset,
    pub rasterized_artwork_pages: Vec<usize>,
    pub warnings: Vec<String>,
    pub losses: Vec<String>,
}

#[derive(Clone, Copy)]
pub(super) struct Text<'a> {
    pub(super) text: &'a str,
    pub(super) bounds: [f64; 4],
    pub(super) color: &'a str,
    pub(super) size: f64,
    pub(super) family: &'a str,
}

pub(super) struct BookStory<'a> {
    pub(super) page: Option<usize>,
    pub(super) name: &'a str,
    pub(super) text: &'a str,
    pub(super) tables: Vec<BookTable<'a>>,
}

pub(super) struct BookTable<'a> {
    pub(super) name: &'a str,
    pub(super) anchor: usize,
    pub(super) header: usize,
    pub(super) rows: Vec<Vec<&'a str>>,
    pub(super) merges: Vec<([usize; 2], [usize; 2])>,
}

struct Edition<'a> {
    layout: &'a Publication,
    scene: PublicationScene<'a>,
    flow: std::sync::Arc<Flow>,
    options: &'a PublicationEditionOptions,
    report: PublicationEditionReport,
}

impl Document {
    /// Reports the selected publication pages and format changes without writing a file.
    pub fn publication_edition_report(
        &self,
        options: &PublicationEditionOptions,
    ) -> Result<PublicationEditionReport, String> {
        Ok(Edition::new(self, options)?.report)
    }

    /// Writes an EPUB 3 package or an editable PowerPoint presentation from publication pages.
    pub fn export_publication(
        &self,
        options: &PublicationEditionOptions,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, PublicationEditionReport), String> {
        let edition = Edition::new(self, options)?;
        if !options.allow_loss && !edition.report.losses.is_empty() {
            return Err(format!(
                "publication export requires consent: {}",
                edition.report.losses.join("; ")
            ));
        }
        let result = match options.format {
            PublicationEditionFormat::Pptx => pptx::write(&edition, &mut cancelled)?,
            _ => epub::write(&edition, &mut cancelled)?,
        };
        Ok((result, edition.report))
    }
}

impl<'a> Edition<'a> {
    fn new(document: &'a Document, options: &'a PublicationEditionOptions) -> Result<Self, String> {
        validate_metadata(options)?;
        let layout = document
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let pages = selected_pages(layout.pages.len(), options.pages.as_deref(), options.format)?;
        let scene = PublicationScene::new(document, layout)?;
        let flow = scene.story_flow(layout)?;
        let overset = flow.overset();
        let mut report = PublicationEditionReport {
            format: options.format,
            pages,
            overset,
            rasterized_artwork_pages: Vec::new(),
            warnings: Vec::new(),
            losses: Vec::new(),
        };
        if options.format != PublicationEditionFormat::Epub && overset.any() {
            report.losses.push(format!(
                "{} overset characters, {} table rows and {} table cells are outside the composed pages",
                overset.characters, overset.table_rows, overset.table_cells
            ));
        }
        if options.format == PublicationEditionFormat::Pptx {
            if layout.width_mm < 25.4 || layout.height_mm < 25.4 {
                return Err(
                    "PowerPoint pages require a width and height of at least 25.4 mm".into(),
                );
            }
            for &ordinal in &report.pages {
                let page = &layout.pages[ordinal - 1];
                let document = scene.artwork(layout, &page.id)?;
                if !pptx::editable_artwork(&document) {
                    report.rasterized_artwork_pages.push(ordinal);
                }
            }
            if !report.rasterized_artwork_pages.is_empty() {
                report.losses.push(format!(
                    "page artwork becomes a picture on pages {}",
                    page_list(&report.rasterized_artwork_pages)
                ));
            }
            report.warnings.push("Text stays editable in positioned boxes. Fonts must be installed on the device opening the slides.".into());
            if layout.stories.has_edition_tables() {
                report
                    .warnings
                    .push("Tables use editable cell artwork and text boxes.".into());
            }
        } else if options.format == PublicationEditionFormat::Epub {
            if layout.stories.has_character_formatting() {
                report.losses.push(
                    "Reflowable EPUB omits manuscript character formatting overrides.".into(),
                );
            }
            report
                .warnings
                .push("Stories reflow in reading order. Page artwork appears as figures.".into());
        } else {
            if layout.stories.has_character_formatting() {
                report.warnings.push("The rendered pages preserve character formatting. Readable text uses the composed fragments.".into());
            }
            report
                .warnings
                .push("Each fixed page contains a rendered page and readable text.".into());
        }
        if layout.stories.has_index() {
            report.warnings.push("Publication index references stay in the native project. The generated index is included as ordinary page or story content.".into());
        }
        Ok(Self {
            layout,
            scene,
            flow,
            options,
            report,
        })
    }

    fn pages(&self) -> impl Iterator<Item = (usize, &Page)> {
        self.report
            .pages
            .iter()
            .map(|&number| (number, &self.layout.pages[number - 1]))
    }

    fn size(&self) -> [f64; 2] {
        [
            self.layout.width_mm * CSS_PX_PER_MM,
            self.layout.height_mm * CSS_PX_PER_MM,
        ]
    }
}

fn page_list(numbers: &[usize]) -> String {
    numbers
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn validate_metadata(options: &PublicationEditionOptions) -> Result<(), String> {
    let valid = |value: &str| value.len() <= 512 && !value.chars().any(char::is_control);
    if options.title.trim().is_empty() || !valid(&options.title) || !valid(&options.author) {
        return Err("publication title and author must be plain text of at most 512 bytes; title is required".into());
    }
    if options.language.len() > 35
        || !options
            .language
            .split('-')
            .enumerate()
            .all(|(index, part)| {
                (1..=8).contains(&part.len())
                    && part.bytes().all(|byte| {
                        byte.is_ascii_alphabetic() || index > 0 && byte.is_ascii_digit()
                    })
            })
    {
        return Err("publication language must be a language tag such as en or fr-CA".into());
    }
    Ok(())
}

fn selected_pages(
    last: usize,
    input: Option<&str>,
    format: PublicationEditionFormat,
) -> Result<Vec<usize>, String> {
    let Some(input) = input else {
        return Ok((1..=last).collect());
    };
    if format == PublicationEditionFormat::Epub {
        return Err("page selection is available for fixed EPUB and PowerPoint".into());
    }
    if input.len() > 1024 {
        return Err("publication page selection exceeds 1024 bytes".into());
    }
    let ordinal = |value: &str| {
        value
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|number| (1..=last).contains(number))
            .ok_or_else(|| format!("invalid publication page position {value:?}"))
    };
    let mut selected = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut add = |number| {
        if seen.insert(number) {
            selected.push(number);
        }
    };
    for range in input.split(',') {
        if let Some((a, b)) = range.split_once('-') {
            let (start, end) = (ordinal(a)?, ordinal(b)?);
            if start <= end {
                (start..=end).for_each(&mut add);
            } else {
                (end..=start).rev().for_each(&mut add);
            }
        } else {
            add(ordinal(range)?);
        }
    }
    Ok(selected)
}

fn page_png(document: &Document, work: &mut u64, opaque: bool) -> Result<Vec<u8>, String> {
    let plan = PngPlan::new(document, None, 1, opaque.then_some("#ffffff"))?;
    *work += plan.pixels + plan.source_pixels;
    if *work > MAX_PIXELS {
        return Err("publication export exceeds 120 million rendered pixels".into());
    }
    encode_png(plan.width, plan.height, plan.render_pixels(document, None)?)
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("publication export cancelled".into())
    } else {
        Ok(())
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
