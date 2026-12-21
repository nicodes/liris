//! Static, non-destructive SDR grading of an ordinary timed picture.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::multicam::{Grade, MULTICAM_MAX_PIXELS};
use crate::{Document, Layer};

pub(crate) const MAX_FRAME_GRADE_PIXELS: u64 = 8_294_400;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClipGradeEdit {
    pub id: String,
    pub exposure: Option<f64>,
    pub contrast: Option<f64>,
    pub saturation: Option<f64>,
    #[serde(default)]
    pub reset: bool,
}

impl ClipGradeEdit {
    fn with_grade(&self, prior: Grade) -> Result<Grade, String> {
        let supplied = [self.exposure, self.contrast, self.saturation]
            .iter()
            .any(Option::is_some);
        if self.reset == supplied {
            return Err("Supply at least one grade value, or reset without values".into());
        }
        let grade = if self.reset {
            Grade::default()
        } else {
            Grade {
                exposure: self.exposure.unwrap_or(prior.exposure),
                contrast: self.contrast.unwrap_or(prior.contrast),
                saturation: self.saturation.unwrap_or(prior.saturation),
            }
        };
        grade.validate()?;
        Ok(grade)
    }
}

impl Document {
    pub(crate) fn require_grade_clip(&self, layer: &Layer) -> Result<super::LayerSpan, String> {
        self.require_root_layer(&layer.id, "grade")?;
        let raster = layer
            .raster
            .as_ref()
            .ok_or("Choose an ordinary timed raster clip")?;
        let span = layer
            .span
            .ok_or("Clip grade requires an explicit timed cut")?;
        span.validate(self.require_timeline()?)?;
        if raster.is_smart()
            || layer.guide
            || layer.instance.is_some()
            || layer.adjustment.is_some()
            || self
                .multicam
                .as_ref()
                .is_some_and(|rig| rig.owns_layer(&layer.id))
        {
            return Err("Use the separate grade controls for multicam. Smart Objects, guides and composition instances cannot have a clip grade".into());
        }
        if raster.pixels() > MULTICAM_MAX_PIXELS {
            return Err(format!(
                "Clip grade supports at most {MULTICAM_MAX_PIXELS} source pixels per clip"
            ));
        }
        Ok(span)
    }

    pub(crate) fn validate_clip_grades(&self) -> Result<(), String> {
        for layer in self
            .layers
            .iter()
            .filter(|layer| layer.clip_grade.is_some())
        {
            self.require_grade_clip(layer)?;
            layer.clip_grade.expect("graded clip").validate()?;
        }
        Ok(())
    }

    /// Reads the clip's effective saved grade and timing range.
    pub fn read_clip_grade(&self, id: &str) -> Result<Value, String> {
        let layer = &self.layers[self.layer_index(id)?];
        let span = self.require_grade_clip(layer)?;
        Ok(
            json!({"id":id,"range":span,"grade":layer.clip_grade.unwrap_or_default(),
            "active":layer.clip_grade.is_some_and(|grade| !grade.is_neutral())}),
        )
    }

    pub(crate) fn set_clip_grade(&mut self, edit: ClipGradeEdit) -> Result<(), String> {
        let index = self.unlocked_index(&edit.id)?;
        let layer = &self.layers[index];
        self.require_grade_clip(layer)?;
        let new = edit.with_grade(layer.clip_grade.unwrap_or_default())?;
        let saved = (!new.is_neutral()).then_some(new);
        if layer.clip_grade == saved {
            return Err("The clip grade already has those values".into());
        }
        self.layers[index].clip_grade = saved;
        Ok(())
    }

    /// Reviews a proposed grade and renders one real composite frame.
    pub fn preview_clip_grade(
        &self,
        edit: &ClipGradeEdit,
        frame: Option<u32>,
    ) -> Result<(Value, Vec<u8>), String> {
        let layer = &self.layers[self.layer_index(&edit.id)?];
        let span = self.require_grade_clip(layer)?;
        let frame = frame.unwrap_or(span.start);
        if !span.contains(frame) {
            return Err("Grade preview frame must be inside the clip's active range".into());
        }
        let mut candidate = self.clone();
        candidate.set_clip_grade(edit.clone())?;
        let mut report = candidate.read_clip_grade(&edit.id)?;
        report["frame"] = json!(frame);
        report["before"] = json!(layer.clip_grade.unwrap_or_default());
        let png = candidate.attribute_frame(frame)?;
        Ok((report, png))
    }

    pub(crate) fn require_no_clip_grade_exchange(&self) -> Result<(), String> {
        if self.layers.iter().any(|layer| layer.clip_grade.is_some()) {
            return Err("Editable exchange cannot preserve saved clip grades. Render the finished frames or movie".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        png_render::encode_png,
        raster::{Placement, decode_rgba},
    };

    #[test]
    fn sampled_clip_grade_preserves_alpha_source_and_ungraded_neighbor() {
        let mut doc = Document::new(8, 6).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":8})])
            .unwrap();
        let source = encode_png(2, 1, vec![64, 64, 64, 128, 90, 90, 90, 255]).unwrap();
        for (id, start, end) in [("a", 0, 4), ("b", 4, 8)] {
            doc.apply_raster(Placement::new(&source, id, 0.0, 0.0).unwrap())
                .unwrap();
            doc.edit(&[json!({"op":"set_span","id":id,"start":start,"end":end})])
                .unwrap();
        }
        let original = doc.attribute_frame(0).unwrap();
        let neighbor = doc.attribute_frame(4).unwrap();
        let source_digest = doc.inspect()["layers"][0]["raster"]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        let edit = ClipGradeEdit {
            id: "a".into(),
            exposure: Some(1.0),
            contrast: None,
            saturation: None,
            reset: false,
        };
        let (_, staged) = doc.preview_clip_grade(&edit, Some(0)).unwrap();
        doc.set_clip_grade(edit).unwrap();
        assert_eq!(doc.attribute_frame(0).unwrap(), staged);
        assert_eq!(doc.attribute_frame(4).unwrap(), neighbor);
        assert_eq!(doc.inspect()["layers"][0]["raster"]["asset"], source_digest);
        assert_eq!(
            decode_rgba(doc.asset_png(&source_digest).unwrap(), false).unwrap(),
            decode_rgba(&source, false).unwrap()
        );
        let (_, _, before) = decode_rgba(&original, false).unwrap();
        let (_, _, after) = decode_rgba(&staged, false).unwrap();
        assert_eq!(before[3], after[3]);
        assert_eq!(after[3], 128);
        assert!(after[0] > before[0] && (i16::from(after[0]) - 90).abs() < 3);
        doc.set_clip_grade(ClipGradeEdit {
            id: "a".into(),
            exposure: None,
            contrast: None,
            saturation: None,
            reset: true,
        })
        .unwrap();
        assert_eq!(doc.attribute_frame(0).unwrap(), original);
    }
}
