//! Editable visible text over immutable PDF artwork.

use std::{collections::BTreeSet, fmt::Write};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Pdf, PdfBox, Source, form, page_id, text, valid_id};

const MAX_LABELS: usize = 256;
const MAX_LINE_BYTES: usize = 160;
pub(super) const ADVANCE: f64 = 0.6;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Label {
    pub(super) id: String,
    pub(super) page: usize,
    /// Absolute PDF baseline, x right and y up.
    pub(super) baseline: [f64; 2],
    pub(super) size: f64,
    pub(super) text: String,
}

impl Label {
    pub(super) fn encoded(&self) -> Result<Vec<u8>, String> {
        let invalid = || {
            format!("Enter one line of printable WinAnsi text, up to {MAX_LINE_BYTES} characters")
        };
        if self.text.len() > 3 * MAX_LINE_BYTES
            || self.text.trim().is_empty()
            || self
                .text
                .chars()
                .any(|ch| ch.is_control() || ch == '\u{00ad}')
        {
            return Err(invalid());
        }
        form::win_ansi(&self.text)
            .filter(|bytes| bytes.len() <= MAX_LINE_BYTES)
            .ok_or_else(invalid)
    }

    fn bounds(&self) -> Result<PdfBox, String> {
        let count = self.encoded()?.len() as f64;
        if !(4.0..=96.0).contains(&self.size) {
            return Err("PDF text font size must be 4 to 96 points".into());
        }
        let [x, y] = self.baseline;
        let size = self.size;
        // Reserve room for ink overhang, descenders and accented capitals.
        PdfBox::checked([
            x - 0.08 * size,
            y - 0.28 * size,
            x + (count * ADVANCE + 0.08) * size,
            y + size,
        ])
    }

    fn check_crop(&self, crop: PdfBox) -> Result<(), String> {
        crop.source_bounds(self.bounds()?)
            .verify_within(crop)
            .map_err(|_| format!("PDF text {:?} would extend outside the page crop", self.id))
    }

    pub(super) fn report(&self, crop: PdfBox, matrix: [f64; 6]) -> Value {
        let baseline = [self.baseline[0] - crop.0[0], crop.0[3] - self.baseline[1]];
        let bounds = self.bounds().ok().map(|bounds| crop.source_bounds(bounds));
        json!({"id": self.id, "page": page_id(self.page), "baseline": baseline,
            "size":self.size, "text":self.text, "font":"Courier", "bounds":bounds,
            "display_bounds":bounds.map(|bounds|bounds.transformed(matrix))})
    }
}

impl Pdf {
    pub(super) fn placed_on(&self, page: usize) -> Vec<&Label> {
        self.placed_text
            .iter()
            .filter(|item| item.page == page)
            .collect()
    }

    pub(super) fn validate_placed_text(&self, source: &Source) -> Result<(), String> {
        if self.placed_text.len() > MAX_LABELS {
            return Err("A PDF project supports at most 256 placed lines".into());
        }
        let mut ids = BTreeSet::new();
        for item in &self.placed_text {
            if !valid_id(&item.id) || !ids.insert(&item.id) {
                return Err("PDF placed text requires unique valid IDs".into());
            }
            item.check_crop(self.crop_geometry(source, item.page)?.1)?;
        }
        Ok(())
    }

    pub(super) fn check_placed_text_crop(&self, page: usize, crop: PdfBox) -> Result<(), String> {
        for item in self.placed_text.iter().filter(|item| item.page == page) {
            item.check_crop(crop)?;
        }
        Ok(())
    }

    pub(super) fn set_placed_text(
        &mut self,
        source: &Source,
        id: String,
        page: &str,
        at: [f64; 2],
        size: f64,
        value: String,
    ) -> Result<(), String> {
        if !valid_id(&id) {
            return Err("Invalid PDF text ID".into());
        }
        let page_id = self.pages[self.position(page)?].id;
        let existing = self.placed_text.iter().position(|item| item.id == id);
        if self.redactions.iter().any(|region| {
            region.page == page_id
                || existing.is_some_and(|index| region.page == self.placed_text[index].page)
        }) {
            return Err(
                "Resolve the pending redactions on the page before changing placed text".into(),
            );
        }
        let artwork = self.page(source, page_id)?;
        let [x, y] = at;
        if !(4.0..=96.0).contains(&size) {
            return Err("PDF text font size must be 4 to 96 points".into());
        }
        let round = |point: f64| (point * 1_000_000.0).round() / 1_000_000.0;
        let label = Label {
            id,
            page: page_id,
            baseline: [round(artwork.crop.0[0] + x), round(artwork.crop.0[3] - y)],
            size: round(size),
            text: value,
        };
        label.check_crop(artwork.crop)?;
        text::check_overlay_state(&source.file, &artwork)?;
        if let Some(index) = existing {
            self.placed_text[index] = label;
        } else {
            if self.placed_text.len() == MAX_LABELS {
                return Err("A PDF project supports at most 256 placed lines".into());
            }
            self.placed_text.push(label);
        }
        self.check_placed_text_crop(page_id, artwork.crop)
    }
}

pub(super) fn paint(labels: &[&Label], font: &str, reset: bool) -> Result<String, String> {
    let mut data = String::from(if reset {
        "Q q\nn\n0 g\n"
    } else {
        "q\nn\n0 g\n"
    });
    for label in labels {
        let [x, y] = label.baseline;
        let size = label.size;
        write!(
            data,
            "BT /{font} {size:.6} Tf 0 Tr 1 0 0 1 {x:.6} {y:.6} Tm <"
        )
        .unwrap();
        for byte in label.encoded()? {
            write!(data, "{byte:02X}").unwrap();
        }
        data.push_str("> Tj ET\n");
    }
    data.push('Q');
    Ok(data)
}
