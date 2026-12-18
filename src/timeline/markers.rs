use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};

use crate::{Document, ProjectError, ProjectFile, valid_hex_paint, valid_layer_id};

pub const MAX_TIMELINE_MARKERS: usize = 128;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineMarkerKind {
    Point,
    Chapter,
    Range,
}

impl TimelineMarkerKind {
    fn name(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Chapter => "chapter",
            Self::Range => "range",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineMarker {
    pub id: String,
    pub kind: TimelineMarkerKind,
    pub start: u32,
    /// Exclusive endpoint for a range. Point and chapter markers have no endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u32>,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineMarkerPatch {
    pub kind: Option<TimelineMarkerKind>,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub name: Option<String>,
    pub comment: Option<String>,
    /// Use "none" to clear the saved color.
    pub color: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TimelineMarkerEdit {
    Add {
        marker: TimelineMarker,
    },
    Update {
        id: String,
        patch: TimelineMarkerPatch,
    },
    Delete {
        id: String,
    },
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.len() > 64 || !valid_layer_id(id) {
        return Err("Marker IDs require 1–64 ASCII letters, digits, underscores, dashes or dots and must start with a letter or underscore".into());
    }
    Ok(())
}

fn validate_marker(marker: &TimelineMarker, frames: u32) -> Result<(), String> {
    validate_id(&marker.id)?;
    if marker.start >= frames {
        return Err(format!(
            "Timeline would exclude marker {:?} at frame {}",
            marker.id, marker.start
        ));
    }
    match (marker.kind, marker.end) {
        (TimelineMarkerKind::Range, Some(end)) if marker.start < end && end <= frames => {}
        (TimelineMarkerKind::Range, _) => {
            return Err(format!(
                "Range marker {:?} requires start < end <= {frames}; end is exclusive",
                marker.id
            ));
        }
        (_, Some(_)) => return Err("Point and chapter markers have no end frame".into()),
        (_, None) => {}
    }
    if marker.name.trim().is_empty()
        || marker.name.chars().count() > 100
        || marker.name.chars().any(char::is_control)
    {
        return Err("Marker names require 1–100 characters without control characters".into());
    }
    if marker.comment.chars().count() > 512
        || marker
            .comment
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(
            "Marker comments support up to 512 characters, including tabs and line breaks".into(),
        );
    }
    if marker
        .color
        .as_ref()
        .is_some_and(|color| color.len() != 7 || !valid_hex_paint(color))
    {
        return Err("Marker color must be #RRGGBB".into());
    }
    Ok(())
}

impl Document {
    pub fn markers(&self) -> Result<&[TimelineMarker], String> {
        self.require_timeline()?;
        Ok(&self.timeline_markers)
    }

    pub fn marker_near(
        &self,
        frame: u32,
        forward: bool,
    ) -> Result<Option<&TimelineMarker>, String> {
        self.require_timeline()?.require_frame(frame)?;
        let marks = self.markers()?;
        if forward {
            Ok(marks.iter().find(|mark| mark.start > frame))
        } else {
            let prior = marks.iter().rev().find(|mark| mark.start < frame);
            Ok(prior.and_then(|prior| marks.iter().find(|mark| mark.start == prior.start)))
        }
    }

    pub(super) fn validate_markers_in(&self, frames: u32) -> Result<(), String> {
        if self.timeline_markers.len() > MAX_TIMELINE_MARKERS {
            return Err(format!(
                "A timeline supports up to {MAX_TIMELINE_MARKERS} markers"
            ));
        }
        let mut ids = HashSet::new();
        let mut previous = None;
        for marker in &self.timeline_markers {
            validate_marker(marker, frames)?;
            if !ids.insert(marker.id.as_str()) {
                return Err(format!("Duplicate marker ID {:?}", marker.id));
            }
            let sort_key = (marker.start, marker.id.as_str());
            if previous.is_some_and(|prior| prior > sort_key) {
                return Err("Timeline markers must be ordered by frame and ID".into());
            }
            previous = Some(sort_key);
        }
        Ok(())
    }

    pub(crate) fn edit_timeline_marker(&mut self, edit: TimelineMarkerEdit) -> Result<(), String> {
        let frames = self.require_timeline()?.frames;
        let markers = &mut self.timeline_markers;
        match edit {
            TimelineMarkerEdit::Add { mut marker } => {
                validate_marker(&marker, frames)?;
                if markers.len() >= MAX_TIMELINE_MARKERS {
                    return Err(format!(
                        "A timeline supports up to {MAX_TIMELINE_MARKERS} markers"
                    ));
                }
                if markers.iter().any(|item| item.id == marker.id) {
                    return Err(format!("Marker ID {:?} already exists", marker.id));
                }
                marker.color = marker.color.map(|value| value.to_ascii_uppercase());
                markers.push(marker);
            }
            TimelineMarkerEdit::Update { id, patch } => {
                validate_id(&id)?;
                let marker = markers
                    .iter_mut()
                    .find(|item| item.id == id)
                    .ok_or_else(|| format!("Unknown marker ID {id:?}"))?;
                if patch.kind.is_none()
                    && patch.start.is_none()
                    && patch.end.is_none()
                    && patch.name.is_none()
                    && patch.comment.is_none()
                    && patch.color.is_none()
                {
                    return Err("Choose at least one marker property to change".into());
                }
                if let Some(kind) = patch.kind {
                    marker.kind = kind;
                    if kind != TimelineMarkerKind::Range {
                        marker.end = None;
                    }
                }
                if let Some(start) = patch.start {
                    marker.start = start;
                }
                if let Some(end) = patch.end {
                    marker.end = Some(end);
                }
                if let Some(name) = patch.name {
                    marker.name = name;
                }
                if let Some(comment) = patch.comment {
                    marker.comment = comment;
                }
                if let Some(color) = patch.color {
                    marker.color = (color != "none").then(|| color.to_ascii_uppercase());
                }
                validate_marker(marker, frames)?;
            }
            TimelineMarkerEdit::Delete { id } => {
                validate_id(&id)?;
                let index = markers
                    .iter()
                    .position(|item| item.id == id)
                    .ok_or_else(|| format!("Unknown marker ID {id:?}"))?;
                markers.remove(index);
            }
        }
        markers.sort_by(|a, b| (a.start, a.id.as_str()).cmp(&(b.start, b.id.as_str())));
        Ok(())
    }

    pub fn marker_csv(&self) -> Result<Vec<u8>, String> {
        use std::fmt::Write;
        let mut output =
            "id,kind,start_frame,end_frame_exclusive,name,comment,color\r\n".to_owned();
        for marker in self.markers()? {
            write!(
                &mut output,
                "{},{},{},",
                marker.id,
                marker.kind.name(),
                marker.start
            )
            .unwrap();
            if let Some(end) = marker.end {
                write!(&mut output, "{end}").unwrap();
            }
            output.push(',');
            csv_text(&mut output, &marker.name);
            output.push(',');
            csv_text(&mut output, &marker.comment);
            output.push(',');
            csv_text(&mut output, marker.color.as_deref().unwrap_or(""));
            output.push_str("\r\n");
        }
        Ok(output.into_bytes())
    }
}

fn csv_text(output: &mut String, value: &str) {
    // Protect spreadsheet imports that ignore leading whitespace when checking a cell.
    output.push('"');
    const FORMULA: [char; 8] = ['=', '+', '-', '@', '＝', '＋', '－', '＠'];
    if value.starts_with(['\t', '\r', '\n']) || value.trim_start().starts_with(FORMULA) {
        output.push('\'');
    }
    for ch in value.chars() {
        if ch == '"' {
            output.push('"');
        }
        output.push(ch);
    }
    output.push('"');
}

impl ProjectFile {
    pub fn marker_csv_at(&self, revision: u64) -> Result<Vec<u8>, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .marker_csv()
            .map_err(ProjectError::InvalidEdit)
    }

    pub fn write_marker_csv(&self, output: &Path, revision: u64) -> Result<usize, ProjectError> {
        let bytes = self.marker_csv_at(revision)?;
        crate::project::store(output, &bytes, false)?;
        Ok(bytes.len())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn add(id: &str, kind: &str, start: u32, end: Option<u32>) -> Value {
        json!({"op":"edit_timeline_marker","edit":{"action":"add","marker":{"id":id,"kind":kind,
            "start":start,"end":end,"name":id,"comment":" \\t=Formula()","color":"#2589a2"}}})
    }

    #[test]
    fn timeline_markers_keep_absolute_frames_and_block_invalid_shortening() {
        let mut doc = Document::new(96, 64).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":32}),
            json!({"op":"create","id":"clip","kind":"rectangle","x":4,"y":4,"width":30,"height":20}),
            json!({"op":"set_span","id":"clip","start":2,"end":10}),
            add("review","range",12,Some(16)),
            add("chapter","chapter",3,None),
            add("aside","point",3,None),
        ]).unwrap();
        assert_eq!(doc.marker_near(2, true).unwrap().unwrap().id, "aside");
        assert_eq!(doc.marker_near(3, true).unwrap().unwrap().id, "review");
        assert_eq!(doc.marker_near(12, false).unwrap().unwrap().id, "aside");
        assert!(doc.marker_near(12, true).unwrap().is_none());
        let before = doc.markers().unwrap().to_vec();
        doc.edit(&[json!({"op":"move_span","id":"clip","start":6})])
            .unwrap();
        assert_eq!(doc.markers().unwrap(), before);
        assert!(
            doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":15})])
                .is_err()
        );
        assert_eq!(doc.markers().unwrap(), before);
        doc.edit(&[json!({"op":"set_timeline","fps":25,"frames":16})])
            .unwrap();
        assert_eq!(doc.markers().unwrap(), before);
        assert!(doc.edit(&[add("empty", "range", 15, Some(15))]).is_err());
        assert!(
            doc.edit(&[add("bad-point", "point", 15, Some(16))])
                .is_err()
        );
        assert!(doc.edit(&[add("bad-frame", "point", 16, None)]).is_err());
        assert!(doc.edit(&[add("aside", "point", 1, None)]).is_err());
        let reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(reopened.markers().unwrap(), before);
    }

    #[test]
    fn timeline_markers_csv_preserves_range_and_neutralizes_formula_text() {
        let mut doc = Document::new(96, 64).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":20}),
            json!({"op":"edit_timeline_marker","edit":{"action":"add","marker":{
                "id":"review","kind":"range","start":12,"end":16,
                "name":"=SUM(2,3)","comment":" \t@link(\"x\")\nSecond line","color":"#2589a2"
            }}}),
        ])
        .unwrap();
        let output = String::from_utf8(doc.marker_csv().unwrap()).unwrap();
        assert!(
            output.starts_with("id,kind,start_frame,end_frame_exclusive,name,comment,color\r\n")
        );
        assert!(output.contains(
            "review,range,12,16,\"'=SUM(2,3)\",\"' \t@link(\"\"x\"\")\nSecond line\",\"#2589A2\""
        ));
        assert_eq!(doc.markers().unwrap()[0].name, "=SUM(2,3)");
    }
}
