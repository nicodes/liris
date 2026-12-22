//! Video viewer annotations. Artwork renderers do not consume these guides.
use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use crate::{Artboard, Document};

pub const VIDEO_GUIDE_MAX_COUNT: usize = 64;
pub const VIDEO_GUIDE_MAX_INPUT: usize = 16 * 1024;
pub const VIDEO_GUIDE_MAX_POSITION: f64 = 1_000_000.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoGuideAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoGuideUnit {
    Pixels,
    Percent,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoGuide {
    pub id: String,
    pub axis: VideoGuideAxis,
    pub unit: VideoGuideUnit,
    pub position: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoGuideSettings {
    pub version: u32,
    #[serde(deserialize_with = "read_guides")]
    pub guides: Vec<VideoGuide>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VideoGuides {
    #[serde(deserialize_with = "read_guides")]
    guides: Vec<VideoGuide>,
    locked: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum VideoGuideEdit {
    Add {
        guide: VideoGuide,
    },
    Move {
        id: String,
        position_px: f64,
    },
    Convert {
        id: String,
        unit: VideoGuideUnit,
    },
    Remove {
        id: String,
    },
    Clear,
    Lock {
        locked: bool,
    },
    Import {
        settings_json: String,
        replace: bool,
    },
}

fn read_guides<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<VideoGuide>, D::Error> {
    struct Bounded;
    impl<'de> de::Visitor<'de> for Bounded {
        type Value = Vec<VideoGuide>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "up to {VIDEO_GUIDE_MAX_COUNT} Video guides")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut guides = Vec::new();
            while guides.len() < VIDEO_GUIDE_MAX_COUNT {
                let Some(guide) = input.next_element()? else {
                    return Ok(guides);
                };
                guides.push(guide);
            }
            if input.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("Too many Video guides"));
            }
            Ok(guides)
        }
    }
    input.deserialize_seq(Bounded)
}

fn bound(position: f64) -> bool {
    (-VIDEO_GUIDE_MAX_POSITION..=VIDEO_GUIDE_MAX_POSITION).contains(&position)
}

fn validate_guides(guides: &[VideoGuide]) -> Result<(), String> {
    if guides.len() > VIDEO_GUIDE_MAX_COUNT {
        return Err(format!(
            "Video guide settings support at most {VIDEO_GUIDE_MAX_COUNT} guides"
        ));
    }
    let mut ids = BTreeSet::new();
    for guide in guides {
        if !Artboard::is_valid_id(&guide.id) || guide.id.len() > 64 {
            return Err("Video guide IDs must be bounded ASCII identifiers".into());
        }
        if !ids.insert(guide.id.as_str()) {
            return Err(format!("Duplicate Video guide ID {:?}", guide.id));
        }
        if !bound(guide.position) {
            return Err(format!(
                "Video guide {:?} position must be finite and within ±{VIDEO_GUIDE_MAX_POSITION}",
                guide.id
            ));
        }
    }
    Ok(())
}

impl VideoGuide {
    fn extent(&self, board: &Artboard) -> f64 {
        match self.axis {
            VideoGuideAxis::Horizontal => board.height,
            VideoGuideAxis::Vertical => board.width,
        }
    }

    fn resolve(&self, board: &Artboard) -> f64 {
        match self.unit {
            VideoGuideUnit::Pixels => self.position,
            VideoGuideUnit::Percent => (self.position / 100.0) * self.extent(board),
        }
    }

    fn move_to(&mut self, board: &Artboard, px: f64) {
        self.position = match self.unit {
            VideoGuideUnit::Pixels => px,
            VideoGuideUnit::Percent => (px / self.extent(board)) * 100.0,
        };
    }
}

impl VideoGuides {
    pub(crate) fn is_empty(&self) -> bool {
        self.guides.is_empty() && !self.locked
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_guides(&self.guides)
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        self.guides
            .iter()
            .position(|item| item.id == id)
            .ok_or_else(|| format!("Unknown Video guide {id:?}"))
    }

    fn edited(&self, board: &Artboard, edit: VideoGuideEdit) -> Result<Self, String> {
        if self.locked && !matches!(edit, VideoGuideEdit::Lock { .. }) {
            return Err("Video guides are locked. Unlock before editing or importing.".into());
        }
        let mut next = self.clone();
        match edit {
            VideoGuideEdit::Add { guide } => next.guides.push(guide),
            VideoGuideEdit::Move { id, position_px } => {
                if !bound(position_px) {
                    return Err(
                        "Move position must be finite and within ±1,000,000 composition pixels"
                            .into(),
                    );
                }
                next.guides[self.index(&id)?].move_to(board, position_px);
            }
            VideoGuideEdit::Convert { id, unit } => {
                let guide = &mut next.guides[self.index(&id)?];
                if guide.unit != unit {
                    let px = guide.resolve(board);
                    guide.unit = unit;
                    guide.move_to(board, px);
                }
            }
            VideoGuideEdit::Remove { id } => {
                next.guides.remove(self.index(&id)?);
            }
            VideoGuideEdit::Clear => next.guides.clear(),
            VideoGuideEdit::Lock { locked } => next.locked = locked,
            VideoGuideEdit::Import {
                settings_json,
                replace,
            } => {
                if settings_json.len() > VIDEO_GUIDE_MAX_INPUT {
                    return Err("Video guide settings exceed 16 KiB".into());
                }
                let settings: VideoGuideSettings = serde_json::from_str(&settings_json)
                    .map_err(|error| format!("Invalid Video guide settings: {error}"))?;
                if settings.version != 1 {
                    return Err("Video guide settings require version 1".into());
                }
                validate_guides(&settings.guides)?;
                if replace {
                    next.guides = settings.guides;
                } else {
                    next.guides.extend(settings.guides);
                }
            }
        }
        next.validate()?;
        Ok(next)
    }

    fn report(&self, board: &Artboard) -> Value {
        let guides: Vec<_> = self
            .guides
            .iter()
            .map(|guide| {
                let extent = guide.extent(board);
                let position_px = guide.resolve(board);
                let (position_percent, in_view) = match guide.unit {
                    VideoGuideUnit::Pixels => (
                        (position_px / extent) * 100.0,
                        (0.0..=extent).contains(&position_px),
                    ),
                    VideoGuideUnit::Percent => {
                        (guide.position, (0.0..=100.0).contains(&guide.position))
                    }
                };
                json!({
                    "guide":guide,
                    "position_px":position_px,
                    "position_percent":position_percent,
                    "in_view":in_view,
                })
            })
            .collect();
        json!({
            "board":board.id,"origin":[board.x,board.y],"size":[board.width,board.height],
            "locked":self.locked,"guides":guides,
        })
    }
}

impl Document {
    fn video_guide_board(&self, board: Option<&str>) -> Result<Artboard, String> {
        self.require_timeline()?;
        self.artboards()
            .iter()
            .find(|item| board.is_none_or(|id| item.id == id))
            .cloned()
            .ok_or_else(|| "Unknown Video composition artboard".into())
    }

    /// Resolve guides against the dimensions and local origin of one composition view.
    pub fn read_video_guides(&self, board: Option<&str>) -> Result<Value, String> {
        let board = self.video_guide_board(board)?;
        Ok(self.video_guides.report(&board))
    }

    pub fn export_video_guides(&self) -> Result<VideoGuideSettings, String> {
        self.require_timeline()?;
        Ok(VideoGuideSettings {
            version: 1,
            guides: self.video_guides.guides.clone(),
        })
    }

    pub fn preview_video_guides(
        &self,
        board: Option<&str>,
        edit: VideoGuideEdit,
    ) -> Result<Value, String> {
        let board = self.video_guide_board(board)?;
        let next = self.video_guides.edited(&board, edit)?;
        Ok(json!({
            "before": self.video_guides.report(&board),
            "after": next.report(&board),
            "changed": next != self.video_guides,
        }))
    }

    pub(crate) fn edit_video_guides(
        &mut self,
        board: Option<&str>,
        edit: VideoGuideEdit,
    ) -> Result<(), String> {
        let board = self.video_guide_board(board)?;
        let next = self.video_guides.edited(&board, edit)?;
        if next == self.video_guides {
            return Err("The Video guide settings already match the proposed edit".into());
        }
        self.video_guides = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_and_moves_on_positive_and_offscreen_axes_without_affecting_frames() {
        let mut doc = Document::new(96, 54).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":8})])
            .unwrap();
        let original = doc.at_frame(4).unwrap().render_png(None, 1, None).unwrap();
        let add = |id, axis, unit, position| {
            json!({"op":"edit_video_guides","edit":{
            "action":"add","guide":{"id":id,"axis":axis,"unit":unit,"position":position}}})
        };
        doc.edit(&[
            add("safe", "horizontal", "percent", 75),
            add("bleed", "vertical", "pixels", -3),
        ])
        .unwrap();
        let measure = doc.read_video_guides(None).unwrap();
        assert_eq!(measure["guides"][0]["position_px"], 40.5);
        assert_eq!(measure["guides"][1]["in_view"], false);
        let convert = json!({"op":"edit_video_guides","edit":{"action":"convert","id":"safe","unit":"pixels"}});
        assert_eq!(
            doc.preview_edit(convert.clone()).unwrap()["after"]["guides"][0]["guide"]["position"],
            40.5
        );
        assert_eq!(doc.read_video_guides(None).unwrap(), measure);
        doc.edit(&[convert]).unwrap();
        doc.edit(&[json!({"op":"edit_video_guides","edit":{"action":"move","id":"safe","position_px":12.5}})]).unwrap();
        assert_eq!(
            doc.read_video_guides(None).unwrap()["guides"][0]["position_px"],
            12.5
        );
        assert_eq!(
            doc.at_frame(4).unwrap().render_png(None, 1, None).unwrap(),
            original
        );
    }
    #[test]
    fn locks_and_imports_are_atomic_and_board_resolution_is_local() {
        let mut doc = Document::new(96, 54).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":8}),
            json!({"op":"add_board","id":"detail","name":"Detail","x":16,"y":8,"width":48,"height":36}),
        ]).unwrap();
        let add = json!({"op":"edit_video_guides","edit":{"action":"add","guide":{
            "id":"safe","axis":"horizontal","unit":"percent","position":75}}});
        doc.edit(std::slice::from_ref(&add)).unwrap();
        let view = doc.read_video_guides(Some("detail")).unwrap();
        assert_eq!(view["origin"], json!([16.0, 8.0]));
        assert_eq!(view["guides"][0]["position_px"], 27.0);
        let duplicate = json!({"op":"edit_video_guides","edit":{"action":"import","settings_json":
            serde_json::to_string(&doc.export_video_guides().unwrap()).unwrap(),"replace":false}});
        assert!(doc.edit(&[duplicate]).unwrap_err().contains("Duplicate"));
        assert_eq!(doc.read_video_guides(Some("detail")).unwrap(), view);
        doc.edit(&[json!({"op":"edit_video_guides","edit":{"action":"lock","locked":true}})])
            .unwrap();
        assert!(doc.edit(&[add]).unwrap_err().contains("locked"));
        assert_eq!(doc.export_video_guides().unwrap().guides.len(), 1);
        assert_eq!(
            doc.read_video_guides(Some("detail")).unwrap()["locked"],
            true
        );
        assert!(doc.read_video_guides(Some("missing")).is_err());
    }
    #[test]
    fn fractional_board_edges_are_exact_and_offscreen_percent_is_not_rounded_visible() {
        let width = 100.03225806451613;
        let mut doc = Document::new(220, 110).unwrap();
        assert!(doc.export_video_guides().is_err());
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":8}),
            json!({"op":"add_board","id":"fractional","name":"Fractional","x":14.5,"y":8,"width":width,"height":60}),
            json!({"op":"edit_video_guides","edit":{"action":"add","guide":{
                "id":"edge","axis":"vertical","unit":"percent","position":100.0}}}),
            json!({"op":"edit_video_guides","edit":{"action":"add","guide":{
                "id":"outside","axis":"vertical","unit":"percent","position":100.00000000000001}}}),
        ]).unwrap();
        let report = doc.read_video_guides(Some("fractional")).unwrap();
        assert_eq!(report["origin"], json!([14.5, 8.0]));
        assert_eq!(report["size"], json!([width, 60.0]));
        assert_eq!(report["guides"][0]["position_px"], width);
        assert_eq!(report["guides"][0]["position_percent"], 100.0);
        assert_eq!(report["guides"][0]["in_view"], true);
        assert_eq!(report["guides"][1]["position_percent"], 100.00000000000001);
        assert_eq!(report["guides"][1]["in_view"], false);
        let pixels = json!({"op":"edit_video_guides","board":"fractional","edit":{
            "action":"convert","id":"edge","unit":"pixels"}});
        let reverted = json!({"op":"edit_video_guides","board":"fractional","edit":{
            "action":"convert","id":"edge","unit":"percent"}});
        assert_eq!(
            doc.preview_edit(pixels.clone()).unwrap()["after"]["guides"][0]["guide"]["position"],
            width
        );
        doc.edit(&[pixels]).unwrap();
        assert_eq!(
            doc.preview_edit(reverted).unwrap()["after"]["guides"][0]["guide"]["position"],
            100.0
        );
    }
}
