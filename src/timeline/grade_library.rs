//! Portable clip grades contain only a versioned SDR color recipe.
use serde::{Deserialize, Serialize};

use super::multicam::Grade;
use crate::Document;

pub const GRADE_PRESET_MAX_BYTES: usize = 8192;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClipGradePreset {
    version: u32,
    name: String,
    exposure: f64,
    contrast: f64,
    saturation: f64,
}

impl ClipGradePreset {
    pub(crate) fn grade(&self) -> Result<Grade, String> {
        if self.version != 1 {
            return Err("Only version 1 clip grade presets are supported".into());
        }
        if self.name.is_empty()
            || self.name.len() > 80
            || self.name.trim() != self.name
            || self
                .name
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
        {
            return Err(
                "Clip grade preset names need 1 to 80 UTF-8 bytes of single-line text".into(),
            );
        }
        let grade = Grade {
            exposure: self.exposure,
            contrast: self.contrast,
            saturation: self.saturation,
        };
        grade.validate()?;
        Ok(grade)
    }

    /// Decode bounded portable JSON. Fields and the version are explicit.
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > GRADE_PRESET_MAX_BYTES {
            return Err("Choose a clip grade preset JSON of at most 8 KiB".into());
        }
        let preset = serde_json::from_slice::<Self>(bytes)
            .map_err(|e| format!("Invalid clip grade preset: {e}"))?;
        preset.grade()?;
        Ok(preset)
    }
}

impl Document {
    pub(crate) fn validate_grade_library_work(&self) -> Result<(), String> {
        use std::collections::{BTreeMap, HashSet};
        let disabled: HashSet<_> = self
            .tracks
            .iter()
            .flat_map(|tracks| tracks.disabled_picture_ids())
            .collect();
        let mut edges = BTreeMap::<u32, i64>::new();
        for layer in self.layers.iter().filter(|layer| {
            layer.visible
                && layer.clip_grade.is_some_and(|grade| !grade.is_neutral())
                && !disabled.contains(layer.id.as_str())
        }) {
            let span = self.require_grade_clip(layer)?;
            let pixels = layer
                .raster
                .as_ref()
                .expect("verified grade raster")
                .pixels() as i64;
            *edges.entry(span.start).or_default() += pixels;
            *edges.entry(span.end).or_default() -= pixels;
        }
        let mut work = 0;
        for (frame, delta) in edges {
            work += delta;
            if work as u64 > super::clip_grade::MAX_FRAME_GRADE_PIXELS {
                return Err(format!(
                    "Combined clip grades exceed the native pixel work limit at frame {frame}"
                ));
            }
        }
        Ok(())
    }

    /// Export a portable grade from a saved ordinary picture clip.
    pub fn export_clip_grade(&self, id: &str, name: &str) -> Result<ClipGradePreset, String> {
        let layer = &self.layers[self.layer_index(id)?];
        self.require_grade_clip(layer)?;
        let grade = layer.clip_grade.unwrap_or_default();
        let preset = ClipGradePreset {
            version: 1,
            name: name.into(),
            exposure: grade.exposure,
            contrast: grade.contrast,
            saturation: grade.saturation,
        };
        preset.grade()?;
        Ok(preset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_grade_requires_complete_versioned_numeric_data() {
        let bytes =
            br#"{"version":1,"name":"Cloud cover","exposure":0.5,"contrast":12,"saturation":94}"#;
        let preset = ClipGradePreset::from_json(bytes).unwrap();
        let grade = preset.grade().unwrap();
        assert_eq!(grade.exposure, 0.5);
        for invalid in [
            br#"{"version":2,"name":"Cloud cover","exposure":0.5,"contrast":12,"saturation":94}"#.as_slice(),
            br#"{"version":1,"name":"Cloud cover","exposure":0.5,"saturation":94}"#.as_slice(),
            br#"{"version":1,"name":"Cloud cover","exposure":0.5,"contrast":12,"saturation":94,"file":"remote"}"#.as_slice(),
            br#"{"version":1,"name":"Cloud cover","exposure":0.5,"contrast":12,"saturation":204}"#.as_slice(),
        ] {
            assert!(ClipGradePreset::from_json(invalid).is_err());
        }
    }
}
