use std::{collections::HashSet, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use super::{Document, valid_layer_id};
use crate::present;

pub(crate) mod arrange;
mod artwork;
mod comments;
pub(crate) use comments::CommentEdit;
pub(super) mod footer;
pub(crate) mod links;
mod masters;
mod media;
mod playback;
pub(crate) use masters::MasterEdit;
pub use media::IMAGE_MAX_BYTES as SLIDE_PICTURE_MAX_BYTES;
pub(crate) use media::MediaEdit;
pub(crate) use playback::{Playback, SlideAvEdit};
pub use playback::{SLIDE_AV_MAX_BYTES, SlideTimingEdit};
mod gif;
mod selection;
pub use gif::{
    SLIDE_GIF_MAX_SECONDS, SLIDE_GIF_MAX_WIDTH, SLIDE_GIF_MIN_SECONDS, SLIDE_GIF_MIN_WIDTH,
    SlideGifInfo, SlideGifOptions,
};
mod images;
pub use images::{SLIDE_IMAGES_MAX_BYTES, SLIDE_IMAGES_MAX_PIXELS, SlideImagesOptions};
mod outline;
pub(super) mod pdf;
mod pptx;
pub use pdf::{PDF_MAX_BYTES, SlidePaper, SlidePdfInfo, SlidePdfLayout, SlidePdfOptions};
pub(crate) mod render;
pub use outline::OUTLINE_MAX_BYTES;
pub(crate) use outline::OutlineImport;
pub use pptx::{
    PPTX_IMPORT_MAX_BYTES, PPTX_MAX_BYTES, PhotoSlideLayout, PhotoSlidesOptions, PowerPointFormat,
};
pub use render::{SLIDE_IMAGE_MAX_SCALE, SlideImageFormat};

pub const MAX_SLIDES: usize = 512;
pub const MAX_SLIDE_TITLE_BYTES: usize = 1024;
pub const MAX_SLIDE_FIELD_BYTES: usize = 64 * 1024;
pub const MAX_DECK_TEXT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SlideTheme {
    #[default]
    Paper,
    Midnight,
    Citrus,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum SlideLayout {
    Title,
    #[default]
    Content,
    Section,
    TwoColumn,
    TitleOnly,
    Blank,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Deck {
    #[serde(default)]
    theme: SlideTheme,
    #[serde(default, deserialize_with = "read_slides")]
    slides: Vec<Slide>,
    #[serde(default, skip_serializing_if = "masters::Masters::is_empty")]
    masters: masters::Masters,
    #[serde(default, skip_serializing_if = "footer::SlideFooter::is_default")]
    footer: footer::SlideFooter,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    comments: Vec<comments::Thread>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Slide {
    id: String,
    layout: SlideLayout,
    title: String,
    body: String,
    secondary: String,
    notes: String,
    hidden: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    custom: Option<masters::Local>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    objects: Vec<media::Object>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    links: Vec<links::Link>,
    #[serde(skip_serializing_if = "playback::Playback::is_default")]
    playback: Playback,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    clips: Vec<playback::av::Clip>,
}

fn read_slides<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Slide>, D::Error> {
    struct Slides;

    impl<'de> de::Visitor<'de> for Slides {
        type Value = Vec<Slide>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded list of slides")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut slides = Vec::new();
            let mut bytes = 0;
            while slides.len() < MAX_SLIDES {
                let Some(slide) = seq.next_element::<Slide>()? else {
                    return Ok(slides);
                };
                slide.validate().map_err(de::Error::custom)?;
                bytes += slide.size();
                if bytes > MAX_DECK_TEXT_BYTES {
                    return Err(de::Error::custom(text_limit()));
                }
                slides.push(slide);
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(slide_limit()));
            }
            Ok(slides)
        }
    }

    deserializer.deserialize_seq(Slides)
}

#[derive(Serialize)]
struct SlideView<'a> {
    id: &'a str,
    layout: SlideLayout,
    title: &'a str,
    body: &'a str,
    secondary: &'a str,
    hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom: Option<&'a masters::Local>,
    #[serde(skip_serializing_if = "is_zero")]
    object_count: usize,
    #[serde(skip_serializing_if = "<[links::Link]>::is_empty")]
    links: &'a [links::Link],
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SlidePatch {
    #[serde(default, deserialize_with = "present")]
    layout: Option<SlideLayout>,
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    body: Option<String>,
    #[serde(default, deserialize_with = "present")]
    secondary: Option<String>,
    #[serde(default, deserialize_with = "present")]
    notes: Option<String>,
    #[serde(default, deserialize_with = "present")]
    hidden: Option<bool>,
}

impl SlidePatch {
    fn is_empty(&self) -> bool {
        self.layout.is_none()
            && self.title.is_none()
            && self.body.is_none()
            && self.secondary.is_none()
            && self.notes.is_none()
            && self.hidden.is_none()
    }

    fn apply(self, slide: &mut Slide) {
        if let Some(layout) = self.layout {
            slide.layout = layout;
        }
        if let Some(title) = self.title {
            slide.title = title;
        }
        if let Some(body) = self.body {
            slide.body = body;
        }
        if let Some(secondary) = self.secondary {
            slide.secondary = secondary;
        }
        if let Some(notes) = self.notes {
            slide.notes = notes;
        }
        if let Some(hidden) = self.hidden {
            slide.hidden = hidden;
        }
    }
}

impl Slide {
    fn size(&self) -> usize {
        self.title.len()
            + self.body.len()
            + self.secondary.len()
            + self.notes.len()
            + self.link_bytes()
            + self
                .custom
                .as_ref()
                .map_or(0, |local| local.text.values().map(String::len).sum())
    }

    fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        for (field, text, max) in [
            ("title", self.title.as_str(), MAX_SLIDE_TITLE_BYTES),
            ("body", self.body.as_str(), MAX_SLIDE_FIELD_BYTES),
            ("secondary", self.secondary.as_str(), MAX_SLIDE_FIELD_BYTES),
            ("notes", self.notes.as_str(), MAX_SLIDE_FIELD_BYTES),
        ] {
            if text.len() > max {
                return Err(format!("slide {field} exceeds {max} UTF-8 bytes"));
            }
            if text
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
            {
                return Err(format!(
                    "slide {field} contains an invalid control character"
                ));
            }
        }
        self.validate_links()?;
        self.playback.validate(self)?;
        playback::av::validate_slide(self)?;
        media::validate_slide(self)
    }

    fn presentation(&self) -> SlideView<'_> {
        SlideView {
            id: &self.id,
            layout: self.layout,
            title: &self.title,
            body: &self.body,
            secondary: &self.secondary,
            hidden: self.hidden,
            custom: self.custom.as_ref(),
            object_count: self.objects.len(),
            links: &self.links,
        }
    }
}

pub(crate) fn strip_media(deck: &mut Value) {
    if let Some(deck) = deck.as_object_mut() {
        deck.remove("comments");
    }
    if let Some(slides) = deck["slides"].as_array_mut() {
        for slide in slides {
            if let Some(object) = slide.as_object_mut() {
                object.remove("clips");
            }
            if let Some(objects) = slide
                .as_object_mut()
                .and_then(|slide| slide.remove("objects"))
            {
                slide["object_count"] = json!(objects.as_array().map_or(0, Vec::len));
            }
        }
    }
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

fn validate_id(id: &str) -> Result<(), String> {
    if !valid_layer_id(id) {
        return Err(format!("invalid slide ID {id:?}"));
    }
    Ok(())
}

impl Deck {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.slides.len() > MAX_SLIDES {
            return Err(slide_limit());
        }
        let mut ids = HashSet::new();
        for slide in &self.slides {
            slide.validate()?;
            if !ids.insert(slide.id.as_str()) {
                return Err(format!("duplicate slide ID {:?}", slide.id));
            }
        }
        for slide in &self.slides {
            for destination in slide
                .links
                .iter()
                .filter_map(|link| link.slide_id.as_deref())
            {
                if !ids.contains(destination) {
                    return Err(format!(
                        "Slide link refers to unknown destination {destination:?}"
                    ));
                }
            }
        }
        self.validate_comments(&ids)?;
        self.footer.validate()?;
        self.masters.validate(&self.slides)?;
        self.validate_media()?;
        playback::av::validate_deck(&self.slides)?;
        self.check_text_size(0, 0)
    }

    fn check_text_size(&self, remove: usize, add: usize) -> Result<(), String> {
        if self.slides.iter().map(Slide::size).sum::<usize>() - remove + add > MAX_DECK_TEXT_BYTES {
            return Err(text_limit());
        }
        Ok(())
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        validate_id(id)?;
        self.slides
            .iter()
            .position(|slide| slide.id == id)
            .ok_or_else(|| format!("unknown slide {id:?}"))
    }

    fn check_new(&self, id: &str) -> Result<(), String> {
        validate_id(id)?;
        if self.slides.len() >= MAX_SLIDES {
            return Err(slide_limit());
        }
        if self.slides.iter().any(|slide| slide.id == id) {
            return Err(format!("duplicate slide ID {id:?}"));
        }
        Ok(())
    }
}

fn text_limit() -> String {
    format!("slide deck exceeds {MAX_DECK_TEXT_BYTES} bytes of text")
}

fn slide_limit() -> String {
    format!("slide deck supports at most {MAX_SLIDES} slides")
}

impl Document {
    /// Lists slides in deck order. Presentation view excludes hidden slides and speaker notes.
    pub fn slides(&self, visible: bool) -> Value {
        let empty = Deck::default();
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .unwrap_or(&empty);
        if visible {
            let slides: Vec<_> = deck
                .slides
                .iter()
                .filter(|slide| !slide.hidden)
                .map(Slide::presentation)
                .collect();
            let mut result = json!({"theme":deck.theme,"slides":slides});
            if !deck.footer.is_default() {
                result["footer"] = json!(deck.footer);
            }
            result
        } else {
            let mut result = json!(deck);
            strip_media(&mut result);
            result
        }
    }

    fn deck_or_create(&mut self) -> &mut Deck {
        self.docs
            .get_or_insert_with(Default::default)
            .deck
            .get_or_insert_with(Deck::default)
    }

    fn deck_mut(&mut self) -> Result<&mut Deck, String> {
        self.docs
            .as_mut()
            .and_then(|docs| docs.deck.as_mut())
            .ok_or_else(|| "document has no slide deck".into())
    }

    pub(crate) fn add_slide(
        &mut self,
        id: String,
        patch: SlidePatch,
        after: Option<&str>,
    ) -> Result<(), String> {
        let deck = self.deck_or_create();
        deck.check_new(&id)?;
        let position = match after {
            Some(after) => deck.index(after)? + 1,
            None => deck.slides.len(),
        };
        let mut slide = Slide {
            id,
            ..Slide::default()
        };
        patch.apply(&mut slide);
        slide.validate()?;
        deck.check_text_size(0, slide.size())?;
        deck.slides.insert(position, slide);
        Ok(())
    }

    pub(crate) fn set_slide(&mut self, id: &str, patch: SlidePatch) -> Result<(), String> {
        if patch.is_empty() {
            return Err("set_slide requires at least one field".into());
        }
        let deck = self.deck_mut()?;
        let index = deck.index(id)?;
        let old = &deck.slides[index];
        let mut slide = old.clone();
        patch.apply(&mut slide);
        slide.keep_linked_text(old)?;
        slide.validate()?;
        deck.check_text_size(old.size(), slide.size())?;
        deck.slides[index] = slide;
        Ok(())
    }

    pub(crate) fn duplicate_slide(&mut self, id: &str, new_id: String) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let index = deck.index(id)?;
        deck.check_new(&new_id)?;
        deck.check_text_size(0, deck.slides[index].size())?;
        let mut slide = deck.slides[index].clone();
        slide.id = new_id;
        deck.slides.insert(index + 1, slide);
        Ok(())
    }

    pub(crate) fn move_slide(&mut self, id: &str, index: usize) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let current = deck.index(id)?;
        if index >= deck.slides.len() {
            return Err(format!("slide index {index} is out of bounds"));
        }
        let slide = deck.slides.remove(current);
        deck.slides.insert(index, slide);
        Ok(())
    }

    pub(crate) fn remove_slide(&mut self, id: &str) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let index = deck.index(id)?;
        if deck.comments.iter().any(|thread| thread.slide == id) {
            return Err("remove the slide's local review threads before deleting the slide".into());
        }
        deck.slides.remove(index);
        for slide in &mut deck.slides {
            slide
                .links
                .retain(|link| link.slide_id.as_deref() != Some(id));
        }
        Ok(())
    }

    pub(crate) fn set_slide_theme(&mut self, theme: SlideTheme) {
        self.deck_or_create().theme = theme;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_coexist_with_paragraphs_and_sheets_and_round_trip() {
        let mut doc = Document::new(40, 60).unwrap();
        assert_eq!(doc.slides(false), json!({"theme":"paper","slides":[]}));
        assert!(doc.inspect().get("docs").is_none());
        doc.edit(&[
            json!({"op":"add_paragraph","id":"intro","text":"Existing"}),
            json!({"op":"add_sheet","id":"data","name":"Data"}),
            json!({"op":"set_cell","sheet":"data","cell":"A1","input":"7"}),
            json!({"op":"set_slide_theme","theme":"midnight"}),
            json!({"op":"add_slide","id":"intro","layout":"title","title":"Hello\n世界","notes":"Pitch\r\nSlide"}),
            json!({"op":"add_slide","id":"end","hidden":true}),
            json!({"op":"add_slide","id":"middle","after":"intro","layout":"two-column","secondary":"Right"}),
            json!({"op":"set_slide","id":"middle","body":"Left","notes":"Notes"}),
        ]).unwrap();
        assert_eq!(
            doc.slides(false)["slides"][0],
            json!({
                "id":"intro","layout":"title","title":"Hello\n世界","body":"",
                "secondary":"","notes":"Pitch\r\nSlide","hidden":false
            })
        );
        let visible = doc.slides(true);
        assert_eq!(visible["theme"], "midnight");
        assert_eq!(visible["slides"].as_array().unwrap().len(), 2);
        assert!(visible["slides"][0].get("notes").is_none());
        assert_eq!(visible["slides"][1]["body"], "Left");
        assert_eq!(visible["slides"][1]["secondary"], "Right");
        assert_eq!(doc.inspect()["docs"]["deck"], doc.slides(false));
        assert_eq!(doc.inspect()["docs"]["paragraphs"][0]["text"], "Existing");
        assert_eq!(
            doc.inspect()["docs"]["sheets"][0]["cells"]["A1"]["value"],
            7.0
        );
        let stored = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(stored).unwrap();
        assert_eq!(reopened.slides(false), doc.slides(false));
    }

    #[test]
    fn duplicates_move_and_removal_preserve_order_and_full_content() {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"a","layout":"blank","hidden":true,"notes":"Keep"}),
            json!({"op":"add_slide","id":"b","layout":"title-only"}),
            json!({"op":"duplicate_slide","id":"a","new_id":"copy"}),
        ])
        .unwrap();
        assert_eq!(
            doc.slides(false)["slides"][1],
            json!({
                "id":"copy","layout":"blank","title":"","body":"","secondary":"","notes":"Keep","hidden":true
            })
        );
        doc.edit(&[
            json!({"op":"move_slide","id":"a","index":2}),
            json!({"op":"remove_slide","id":"copy"}),
        ])
        .unwrap();
        assert_eq!(doc.slides(false)["slides"][0]["id"], "b");
        assert_eq!(doc.slides(false)["slides"][1]["id"], "a");
        doc.edit(&[
            json!({"op":"remove_slide","id":"a"}),
            json!({"op":"remove_slide","id":"b"}),
        ])
        .unwrap();
        assert_eq!(doc.slides(false)["slides"], json!([]));
    }

    #[test]
    fn rejects_invalid_batches_and_corrupt_slides() {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[json!({"op":"add_slide","id":"a"})]).unwrap();
        let initial = doc.slides(false);
        for edit in [
            json!({"op":"set_slide","id":"a","title":"🚗".repeat(257)}),
            json!({"op":"set_slide","id":"a","body":"\u{0000}"}),
            json!({"op":"set_slide","id":"a","body":null}),
            json!({"op":"set_slide","id":"a"}),
            json!({"op":"set_slide","id":"a","after":"a"}),
            json!({"op":"add_slide","id":"b","layout":"grid"}),
            json!({"op":"set_slide_theme","theme":"black"}),
            json!({"op":"add_slide","id":"a"}),
            json!({"op":"add_slide","id":"@selection"}),
            json!({"op":"move_slide","id":"a","index":1}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"set_slide","id":"a","title":"temporary"}),
                    edit.clone()
                ])
                .is_err(),
                "{edit}"
            );
            assert_eq!(doc.slides(false), initial);
        }
        let mut saved = serde_json::to_value(&doc).unwrap();
        let slides = saved["docs"]["deck"]["slides"].as_array_mut().unwrap();
        slides.push(slides[0].clone());
        assert!(serde_json::from_value::<Document>(saved).is_err());
    }

    #[test]
    fn enforces_deck_count_and_cumulative_text_before_insertion() {
        let mut doc = Document::new_docs().unwrap();
        let changes: Vec<_> = (0..MAX_SLIDES)
            .map(|index| json!({"op":"add_slide","id":format!("slide-{index}")}))
            .collect();
        doc.edit(&changes).unwrap();
        assert!(
            doc.edit(&[json!({"op":"duplicate_slide","id":"slide-0","new_id":"too-many"})])
                .is_err()
        );

        let mut saved = serde_json::to_value(&doc).unwrap();
        let slides = saved["docs"]["deck"]["slides"].as_array_mut().unwrap();
        slides.push(json!({"id":"too-many"}));
        assert!(
            serde_json::from_value::<Document>(saved)
                .unwrap_err()
                .to_string()
                .contains("at most 512 slides")
        );

        let full = "x".repeat(MAX_SLIDE_FIELD_BYTES);
        let mut doc = Document::new_docs().unwrap();
        let changes: Vec<_> = (0..(MAX_DECK_TEXT_BYTES / MAX_SLIDE_FIELD_BYTES))
            .map(|index| json!({"op":"add_slide","id":format!("slide-{index}"),"notes":full}))
            .collect();
        doc.edit(&changes).unwrap();
        assert!(
            doc.edit(&[json!({"op":"duplicate_slide","id":"slide-0","new_id":"overflow"})])
                .is_err()
        );
        assert!(
            doc.edit(&[json!({"op":"set_slide","id":"slide-0","body":"x"})])
                .is_err()
        );
    }
}
