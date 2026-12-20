use std::{collections::HashMap, fmt::Write as _};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, PPTX_MAX_BYTES, Palette, SlidePart, art, open_xml};
use crate::present;

const PAGE_WIDTH: u32 = 960;
const PAGE_HEIGHT: u32 = 540;
const GUTTER: f64 = 12.0;
const TITLE_TOP: f64 = 8.0;
const TITLE_RESERVE: f64 = 48.0;
const CAPTION_RESERVE: f64 = 26.0;
const CAPTION_GUTTER: f64 = 4.0;
const TEXT_HEIGHT: f64 = 28.8;

/// How committed photos are arranged on each slide.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub enum PhotoSlideLayout {
    #[default]
    #[serde(rename = "fit")]
    Fit,
    #[serde(rename = "1")]
    One,
    #[serde(rename = "2")]
    Two,
    #[serde(rename = "4")]
    Four,
    #[serde(rename = "1title")]
    OneWithTitle,
    #[serde(rename = "2title")]
    TwoWithTitle,
    #[serde(rename = "4title")]
    FourWithTitle,
}

impl PhotoSlideLayout {
    fn grid(self) -> (usize, usize) {
        match self {
            Self::Fit | Self::One | Self::OneWithTitle => (1, 1),
            Self::Two | Self::TwoWithTitle => (2, 1),
            Self::Four | Self::FourWithTitle => (2, 2),
        }
    }

    fn has_title(self) -> bool {
        matches!(
            self,
            Self::OneWithTitle | Self::TwoWithTitle | Self::FourWithTitle
        )
    }

    fn margin(self) -> f64 {
        if matches!(self, Self::Fit) {
            18.0
        } else {
            36.0
        }
    }
}

/// Selects a Photo library scope and an editable PowerPoint layout.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoSlidesOptions {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub album: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub filter: Option<String>,
    #[serde(default)]
    pub layout: PhotoSlideLayout,
    #[serde(default)]
    pub captions: bool,
}

#[derive(Serialize)]
pub(super) struct Picture<'a> {
    id: &'a str,
    asset: &'a str,
    #[serde(skip)]
    pub(super) media: usize,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<&'a str>,
}

#[derive(Serialize)]
pub(super) struct Page<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    pub(super) pictures: Vec<Picture<'a>>,
}

struct Plan<'a> {
    slides: Vec<Page<'a>>,
    media: Vec<&'a str>,
}

impl Document {
    fn photo_slides_plan(&self, options: &PhotoSlidesOptions) -> Result<Plan<'_>, String> {
        if options.album.is_some() && options.filter.is_some() {
            return Err("select a photo album or a saved filter".into());
        }
        let photos = self.photos_for_slides(options.album.as_deref(), options.filter.as_deref())?;
        if photos.is_empty() {
            return Err("Photo slide export requires at least one matching photo".into());
        }
        let (columns, rows) = options.layout.grid();
        let margin = options.layout.margin();
        let title_reserve = if options.layout.has_title() {
            TITLE_RESERVE
        } else {
            0.0
        };
        let caption_reserve = if options.captions {
            CAPTION_RESERVE
        } else {
            0.0
        };
        let top = margin + title_reserve;
        let cell_width =
            (f64::from(PAGE_WIDTH) - 2.0 * margin - (columns - 1) as f64 * GUTTER) / columns as f64;
        let cell_height =
            (f64::from(PAGE_HEIGHT) - margin - top - (rows - 1) as f64 * GUTTER) / rows as f64;
        let image_height = cell_height - caption_reserve;
        let mut media = Vec::new();
        let mut media_by_digest = HashMap::new();
        let mut slides = Vec::new();
        for group in photos.chunks(columns * rows) {
            let title = options.layout.has_title().then(|| stem(&group[0].name));
            let pictures = group
                .iter()
                .enumerate()
                .map(|(slot, photo)| {
                    let digest = photo.asset.as_str();
                    let media_number = *media_by_digest.entry(digest).or_insert_with(|| {
                        media.push(digest);
                        media.len()
                    });
                    let natural_width = f64::from(photo.width);
                    let natural_height = f64::from(photo.height);
                    let scale = (cell_width / natural_width).min(image_height / natural_height);
                    let width = natural_width * scale;
                    let height = natural_height * scale;
                    let column = (slot % columns) as f64;
                    let row = (slot / columns) as f64;
                    Picture {
                        id: &photo.id,
                        asset: digest,
                        media: media_number,
                        x: margin + column * (cell_width + GUTTER) + (cell_width - width) * 0.5,
                        y: top + row * (cell_height + GUTTER) + (image_height - height) * 0.5,
                        width,
                        height,
                        caption: options.captions.then(|| stem(&photo.name)),
                    }
                })
                .collect();
            slides.push(Page { title, pictures });
        }
        Ok(Plan { slides, media })
    }

    /// Plans a read-only Photo presentation using committed image dimensions and asset digests.
    pub fn preview_photo_slides(&self, options: &PhotoSlidesOptions) -> Result<Value, String> {
        let plan = self.photo_slides_plan(options)?;
        Ok(json!({"layout":options.layout,"captions":options.captions,
            "width":PAGE_WIDTH,"height":PAGE_HEIGHT,"slides":plan.slides}))
    }

    /// Exports committed photos as editable PowerPoint pictures, separate from the project's deck.
    pub fn export_photo_slides(&self, options: &PhotoSlidesOptions) -> Result<Vec<u8>, String> {
        let plan = self.photo_slides_plan(options)?;
        let mut remaining = PPTX_MAX_BYTES;
        let media: Vec<_> = plan
            .media
            .iter()
            .map(|digest| {
                let png = self
                    .asset_png(digest)
                    .ok_or("missing committed photo PNG")?;
                remaining = remaining
                    .checked_sub(png.len())
                    .ok_or("photo slide media exceeds the 32 MiB PPTX limit")?;
                Ok::<_, String>(png)
            })
            .collect::<Result<_, _>>()?;
        Self::encode_deck(
            plan.slides.iter().map(SlidePart::Photos),
            &Palette::from(crate::docs::SlideTheme::Paper),
            false,
            &media,
            None,
            None,
        )
    }
}

fn stem(name: &str) -> &str {
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match leaf.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => leaf,
    }
}

pub(super) fn slide_xml(page: &Page<'_>) -> Result<String, String> {
    let mut xml = open_xml("sld", "");
    xml.push_str("<p:cSld>");
    art::background(&mut xml, "FFFFFF");
    art::start_tree(&mut xml);
    if let Some(title) = page.title {
        art::text_box(
            &mut xml,
            2,
            title,
            art::BoxGeometry {
                x: 36.0,
                y: TITLE_TOP,
                width: 888.0,
                height: TEXT_HEIGHT,
            },
            art::BoxStyle {
                color: "000000",
                font: "Arial",
                size: 24.0,
                leading: 100_000,
                bold: false,
            },
        )?;
    }
    for (index, picture) in page.pictures.iter().enumerate() {
        let [x, y, width, height] = [picture.x, picture.y, picture.width, picture.height]
            .map(|coordinate| (coordinate * 12_700.0).round() as u32);
        let id = 3 + index * 2;
        let relationship = index + 2;
        let _ = write!(
            xml,
            concat!(
                r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Picture"/>"#,
                r#"<p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>"#,
                r#"<p:blipFill><a:blip r:embed="rId{relationship}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>"#,
                r#"<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/></a:xfrm>"#,
                r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
            ),
            id = id,
            relationship = relationship,
            x = x,
            y = y,
            width = width,
            height = height
        );
        if let Some(caption) = picture.caption {
            art::text_box(
                &mut xml,
                id + 1,
                caption,
                art::BoxGeometry {
                    x: picture.x,
                    y: picture.y + picture.height + CAPTION_GUTTER,
                    width: picture.width,
                    height: TEXT_HEIGHT,
                },
                art::BoxStyle {
                    color: "000000",
                    font: "Arial",
                    size: 12.0,
                    leading: 100_000,
                    bold: false,
                },
            )?;
        }
    }
    xml.push_str("</p:spTree></p:cSld>");
    xml.push_str(art::COLOR_OVERRIDE);
    xml.push_str("</p:sld>");
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use base64::{Engine, engine::general_purpose::STANDARD};

    use super::*;
    use crate::png_render::encode_png;

    fn add(id: &str, name: &str, width: u32, height: u32) -> Value {
        let png = encode_png(
            width,
            height,
            [80, 60, 40, 127].repeat((width * height) as usize),
        )
        .unwrap();
        json!({"op":"add_photo","id":id,"name":name,"image_data":STANDARD.encode(png)})
    }

    fn options(value: Value) -> PhotoSlidesOptions {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn layouts_share_scope_order_geometry_and_unfilled_final_slots() {
        let mut document = Document::new(20, 20).unwrap();
        document
            .edit(&[
                add("first", "Scott & Shore.PNG", 12, 4),
                add("second", "Two.jpeg", 4, 12),
                add("third", "Third", 8, 8),
                add("rejected", "Skip.png", 12, 4),
                json!({"op":"set_photo","id":"first","rating":4}),
                json!({"op":"set_photo","id":"second","rating":4}),
                json!({"op":"set_photo","id":"third","rating":4}),
                json!({"op":"add_album","id":"chosen","name":"Chosen"}),
                json!({"op":"include_photo","id":"second","album":"chosen"}),
                json!({"op":"include_photo","id":"first","album":"chosen"}),
                json!({"op":"save_filter","id":"picks","name":"Picks","query":{"rating":4}}),
            ])
            .unwrap();
        let initial = document.inspect();
        for (layout, per_page, titled) in [
            ("fit", 1, false),
            ("1", 1, false),
            ("2", 2, false),
            ("4", 4, false),
            ("1title", 1, true),
            ("2title", 2, true),
            ("4title", 4, true),
        ] {
            let chosen = options(json!({"filter":"picks","layout":layout,"captions":true}));
            let plan = document.photo_slides_plan(&chosen).unwrap();
            assert_eq!(plan.slides.len(), 3_usize.div_ceil(per_page));
            assert_eq!(
                plan.slides.last().unwrap().pictures.len(),
                (3 - 1) % per_page + 1
            );
            assert_eq!(plan.slides[0].title, titled.then_some("Scott & Shore"));
            let pictures: Vec<_> = plan.slides.iter().flat_map(|page| &page.pictures).collect();
            assert_eq!(
                pictures.iter().map(|pic| pic.id).collect::<Vec<_>>(),
                ["first", "second", "third"]
            );
            for (picture, ratio) in pictures.into_iter().zip([3.0, 1.0 / 3.0, 1.0]) {
                assert!((picture.width / picture.height - ratio).abs() < 1e-12);
                assert!(picture.x >= 18.0 && picture.y >= 18.0);
                assert!(
                    picture.x + picture.width <= 960.0
                        && picture.y + picture.height + TEXT_HEIGHT <= 540.0
                );
            }
        }
        let album = document
            .photo_slides_plan(&options(json!({"album":"chosen","layout":"2"})))
            .unwrap();
        assert_eq!(album.slides[0].pictures[0].id, "first");
        assert_eq!(album.slides[0].pictures[1].id, "second");
        let fit = document
            .photo_slides_plan(&PhotoSlidesOptions::default())
            .unwrap();
        let first = &fit.slides[0].pictures[0];
        assert_eq!(
            [first.x, first.y, first.width, first.height],
            [18.0, 116.0, 924.0, 308.0]
        );
        assert!(
            document
                .preview_photo_slides(&options(json!({"album":"chosen","filter":"picks"})))
                .is_err()
        );
        assert!(
            document
                .preview_photo_slides(&options(json!({"album":"missing"})))
                .is_err()
        );
        assert!(serde_json::from_value::<PhotoSlidesOptions>(json!({"album":null})).is_err());
        assert_eq!(document.inspect(), initial);
    }

    #[test]
    fn zip_contains_committed_pngs_and_editable_nonidentifying_shapes() {
        let mut document = Document::new_docs().unwrap();
        document.edit(&[
            add("private-id", "Coast <&>.png", 4, 3),
            add("copy", "Private copy.png", 4, 3),
            add("other", "Private other.png", 4, 3),
            json!({"op":"develop_photo","id":"other","masks":[{"id":"private-mask","name":"Private mask","exposure":1.0,
                "components":[{"kind":"linear","start":[0.8,0.0],"end":[1.0,0.0]}]}]}),
            json!({"op":"add_slide","id":"unrelated","title":"Private document text"}),
        ]).unwrap();
        let before = document.inspect();
        let opts = options(json!({"layout":"4"}));
        let plan = document.photo_slides_plan(&opts).unwrap();
        assert_eq!(plan.media.len(), 2);
        let encoded = document.export_photo_slides(&opts).unwrap();
        assert_eq!(encoded, document.export_photo_slides(&opts).unwrap());
        let mut archive = zip::ZipArchive::new(Cursor::new(&encoded)).unwrap();
        let mut images = 0;
        for index in 0..archive.len() {
            let mut part = archive.by_index(index).unwrap();
            let path = part.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            part.read_to_end(&mut bytes).unwrap();
            if path.starts_with("ppt/media/") {
                assert_eq!(path, format!("ppt/media/image{}.png", images + 1));
                assert_eq!(bytes, document.asset_png(plan.media[images]).unwrap());
                images += 1;
            } else {
                let xml = std::str::from_utf8(&bytes).unwrap();
                let parsed = roxmltree::Document::parse(xml).unwrap();
                for private in ["Private", "private-id", "Coast", "private-mask"] {
                    assert!(!xml.contains(private), "{path}");
                }
                if path == "ppt/slides/slide1.xml" {
                    assert_eq!(
                        parsed
                            .descendants()
                            .filter(|node| node.has_tag_name((super::super::PRESENTATION, "pic")))
                            .count(),
                        3
                    );
                }
                if path == "ppt/slides/_rels/slide1.xml.rels" {
                    assert_eq!(xml.matches("../media/image1.png").count(), 2);
                    assert_eq!(xml.matches("../media/image2.png").count(), 1);
                }
            }
        }
        assert_eq!(images, 2);
        let reopened = Document::from_pptx(&encoded).unwrap();
        let objects = reopened.read_slide_media("slide-1").unwrap();
        assert_eq!(objects["objects"].as_array().unwrap().len(), 3);
        assert!(
            objects["objects"]
                .as_array()
                .unwrap()
                .iter()
                .all(|object| object["content"]["kind"] == "image")
        );
        let titles = document
            .export_photo_slides(&options(json!({"layout":"4title","captions":true})))
            .unwrap();
        let mut titled_archive = zip::ZipArchive::new(Cursor::new(titles)).unwrap();
        let mut slide = String::new();
        titled_archive
            .by_name("ppt/slides/slide1.xml")
            .unwrap()
            .read_to_string(&mut slide)
            .unwrap();
        assert_eq!(slide.matches("Coast &lt;&amp;&gt;").count(), 2);
        assert!(!slide.contains("Private document text"));
        assert_eq!(document.inspect(), before);
    }
}
