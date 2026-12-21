use serde::{Deserialize, Serialize};

use super::{
    Publication, PublicationOverset,
    proof::{MAX_PROOF_SCALE, POINTS_PER_MM, ProofSheet, render_sheets},
    scene::PublicationScene,
};
use crate::Document;

const MAX_SPACE_BETWEEN: f64 = 10_000.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublicationBookletKind {
    #[default]
    SaddleStitch,
    TwoUpConsecutive,
}

#[derive(Clone, Copy, Debug)]
pub struct PublicationBookletOptions {
    pub kind: PublicationBookletKind,
    pub space_between_pt: f64,
    pub scale: u32,
    pub allow_overset: bool,
}

impl Default for PublicationBookletOptions {
    fn default() -> Self {
        Self {
            kind: PublicationBookletKind::SaddleStitch,
            space_between_pt: 0.0,
            scale: 2,
            allow_overset: false,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PublicationBooklet {
    pub kind: PublicationBookletKind,
    pub source_pages: usize,
    pub blank_slots: usize,
    pub pdf_pages: usize,
    pub physical_sheets_if_duplex: Option<usize>,
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub requested_space_between_pt: f64,
    pub space_between_pt: f64,
    pub sheet_width_pt: f64,
    pub sheet_height_pt: f64,
    pub scale: u32,
    pub overset: PublicationOverset,
    pub export_allowed: bool,
    pub sides: Vec<PublicationBookletSide>,
}

#[derive(Debug, Serialize)]
pub struct PublicationBookletSide {
    pub pdf_page: usize,
    pub sheet: Option<usize>,
    pub face: Option<&'static str>,
    pub left: Option<PublicationBookletPage>,
    pub right: Option<PublicationBookletPage>,
}

#[derive(Debug, Serialize)]
pub struct PublicationBookletPage {
    pub page: usize,
    pub id: String,
    pub name: String,
}

impl PublicationBookletOptions {
    fn space_between(self) -> Result<f64, String> {
        if !self.space_between_pt.is_finite() || self.space_between_pt > MAX_SPACE_BETWEEN {
            return Err(format!(
                "Booklet spacing must be finite and at most {MAX_SPACE_BETWEEN} points"
            ));
        }
        if !(1..=MAX_PROOF_SCALE).contains(&self.scale) {
            return Err(format!(
                "publication PDF scale must be from 1 to {MAX_PROOF_SCALE}"
            ));
        }
        Ok(self.space_between_pt.max(0.0))
    }
}

impl Document {
    /// Reviews the sequence and physical dimensions of an imposed publication.
    pub fn preview_publication_booklet(
        &self,
        options: PublicationBookletOptions,
    ) -> Result<PublicationBooklet, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let spacing = options.space_between()?;
        let overset = PublicationScene::new(self, layout)?
            .story_flow(layout)?
            .overset();
        Ok(impose(layout, options, spacing, overset))
    }

    /// Renders printer spreads without changing the publication or contacting a printer.
    pub fn export_publication_booklet(
        &self,
        options: PublicationBookletOptions,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, PublicationBooklet), String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let spacing = options.space_between()?;
        if cancelled() {
            return Err("publication booklet export cancelled".into());
        }
        let scene = PublicationScene::new(self, layout)?;
        let overset = scene.story_flow(layout)?.overset();
        let plan = impose(layout, options, spacing, overset);
        if !plan.export_allowed {
            return Err(format!(
                "publication has {} overset characters, {} unplaced table rows and {} overset table cells in {} stories; fit the content or explicitly allow overset in the booklet",
                overset.characters, overset.table_rows, overset.table_cells, overset.stories
            ));
        }
        let sheets = plan.sides.iter().map(|side| ProofSheet {
            width: plan.sheet_width_pt,
            pages: [
                (0.0, side.left.as_ref()),
                (plan.page_width_pt + spacing, side.right.as_ref()),
            ]
            .into_iter()
            .filter_map(|(x, page)| page.map(|page| (x, page.id.as_str())))
            .collect(),
        });
        let bytes = render_sheets(&scene, layout, options.scale, sheets, "", &mut cancelled)?;
        Ok((bytes, plan))
    }
}

fn impose(
    layout: &Publication,
    options: PublicationBookletOptions,
    spacing: f64,
    overset: PublicationOverset,
) -> PublicationBooklet {
    let source_pages = layout.pages.len();
    let saddle = options.kind == PublicationBookletKind::SaddleStitch;
    let padded = if saddle {
        source_pages.next_multiple_of(4)
    } else {
        source_pages.next_multiple_of(2)
    };
    let info = |index: usize| {
        layout.pages.get(index).map(|page| PublicationBookletPage {
            page: index + 1,
            id: page.id.clone(),
            name: page.name.clone(),
        })
    };
    let sides = (0..padded / 2)
        .map(|index| {
            let (mut left, mut right) = (index * 2, index * 2 + 1);
            if saddle {
                (left, right) = (padded - 1 - index, index);
                if index % 2 == 1 {
                    std::mem::swap(&mut left, &mut right);
                }
            }
            PublicationBookletSide {
                pdf_page: index + 1,
                sheet: saddle.then_some(index / 2 + 1),
                face: saddle.then_some(if index % 2 == 0 { "front" } else { "back" }),
                left: info(left),
                right: info(right),
            }
        })
        .collect::<Vec<_>>();
    let width = layout.width_mm * POINTS_PER_MM;
    let height = layout.height_mm * POINTS_PER_MM;
    PublicationBooklet {
        kind: options.kind,
        source_pages,
        blank_slots: padded - source_pages,
        pdf_pages: sides.len(),
        physical_sheets_if_duplex: saddle.then_some(padded / 4),
        page_width_pt: width,
        page_height_pt: height,
        requested_space_between_pt: options.space_between_pt,
        space_between_pt: spacing,
        sheet_width_pt: width * 2.0 + spacing,
        sheet_height_pt: height,
        scale: options.scale,
        overset,
        export_allowed: !overset.any() || options.allow_overset,
        sides,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fixture(count: usize) -> Document {
        let mut doc = Document::new(240, 200).unwrap();
        doc.edit(&[json!({"op":"publication","edit":{
            "action":"start","width_mm":80.0/POINTS_PER_MM,"height_mm":110.0/POINTS_PER_MM,
            "facing":true,"start_side":"left","start_number":7,
            "margins":{"top":4.0,"bottom":6.0,"inside":3.0,"outside":3.0},
        }})])
        .unwrap();
        for page in 2..=count {
            doc.edit(&[json!({"op":"publication","edit":{
                "action":"add_page","id":format!("page-{page}"),"name":format!("Leaf {page}"),"parent":null,
            }})]).unwrap();
        }
        doc
    }

    fn pairs(plan: &PublicationBooklet) -> Vec<[Option<usize>; 2]> {
        plan.sides
            .iter()
            .map(|side| {
                [
                    side.left.as_ref().map(|p| p.page),
                    side.right.as_ref().map(|p| p.page),
                ]
            })
            .collect()
    }

    #[test]
    fn booklet_plans_both_orders_and_padding_independently_of_saved_folios() {
        let doc = fixture(5);
        let saddle = PublicationBookletOptions {
            space_between_pt: 12.5,
            ..Default::default()
        };
        let preview = doc.preview_publication_booklet(saddle).unwrap();
        assert_eq!(preview.blank_slots, 3);
        assert_eq!(preview.physical_sheets_if_duplex, Some(2));
        assert_eq!(
            pairs(&preview),
            [
                [None, Some(1)],
                [Some(2), None],
                [None, Some(3)],
                [Some(4), Some(5)]
            ]
        );
        assert_eq!(preview.sides[1].face, Some("back"));
        assert_eq!(preview.sides[2].sheet, Some(2));
        let saved = doc.inspect();
        let (bytes, exported) = doc.export_publication_booklet(saddle, || false).unwrap();
        assert_eq!(pairs(&exported), pairs(&preview));
        let pdf = String::from_utf8_lossy(&bytes);
        assert_eq!(
            pdf.matches("/MediaBox [0 0 172.50000000 110.00000000]")
                .count(),
            4
        );
        assert!(pdf.contains("/Count 4 "));
        assert_eq!(doc.inspect(), saved);
        let two = PublicationBookletOptions {
            kind: PublicationBookletKind::TwoUpConsecutive,
            space_between_pt: -5.0,
            ..Default::default()
        };
        let plan = doc.preview_publication_booklet(two).unwrap();
        assert_eq!(plan.space_between_pt, 0.0);
        assert_eq!(plan.blank_slots, 1);
        assert_eq!(
            pairs(&plan),
            [[Some(1), Some(2)], [Some(3), Some(4)], [Some(5), None]]
        );
        assert_eq!(plan.physical_sheets_if_duplex, None);
        let single = fixture(1).preview_publication_booklet(saddle).unwrap();
        assert_eq!(pairs(&single), [[None, Some(1)], [None, None]]);
    }

    #[test]
    fn booklet_requires_overset_consent_and_honors_cancel_and_spacing_limits() {
        let mut doc = fixture(1);
        doc.edit(&[json!({"op":"story","edit":{"action":"add_story","id":"loose","name":"Loose","text":"Still unplaced."}})]).unwrap();
        let options = PublicationBookletOptions::default();
        let preview = doc.preview_publication_booklet(options).unwrap();
        assert!(!preview.export_allowed);
        assert!(preview.overset.any());
        assert!(
            doc.export_publication_booklet(options, || false)
                .unwrap_err()
                .contains("overset")
        );
        let options = PublicationBookletOptions {
            allow_overset: true,
            ..options
        };
        assert!(doc.export_publication_booklet(options, || false).is_ok());
        assert!(
            doc.export_publication_booklet(options, || true)
                .unwrap_err()
                .contains("cancelled")
        );
        let invalid = PublicationBookletOptions {
            space_between_pt: f64::INFINITY,
            ..options
        };
        assert!(doc.preview_publication_booklet(invalid).is_err());
    }
}
