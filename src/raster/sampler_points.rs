use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, PNG_MAX_DIMENSION, PNG_MAX_PIXELS, png_render::PngPlan, valid_layer_id};

pub(crate) const MAX_POINTS: usize = 10;
pub(crate) const WINDOW_SIZES: [u32; 7] = [1, 3, 5, 11, 31, 51, 101];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SamplerPoint {
    id: String,
    pixel: [u32; 2],
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SamplerPointEdit {
    Add { id: String, x: f64, y: f64 },
    Move { id: String, x: f64, y: f64 },
    Delete { id: String },
    Clear {},
}

impl Document {
    pub(crate) fn validate_sampler_points(&self) -> Result<(), String> {
        Self::validate_saved_sampler_points(&self.photo_sampler_points)
    }

    fn validate_saved_sampler_points(points: &[SamplerPoint]) -> Result<(), String> {
        if points.len() > MAX_POINTS {
            return Err(format!("Photo supports up to {MAX_POINTS} sampler points"));
        }
        let mut ids = HashSet::new();
        for point in points {
            if point.id.len() > 48 || !valid_layer_id(&point.id) || !ids.insert(&point.id) {
                return Err(format!(
                    "Invalid or duplicate sampler point ID {:?}",
                    point.id
                ));
            }
            if point.pixel.iter().any(|&n| n >= PNG_MAX_DIMENSION) {
                return Err(
                    "Saved sampler point exceeds the supported pixel coordinate limit".into(),
                );
            }
        }
        Ok(())
    }

    fn sampler_canvas(&self) -> Result<[u32; 2], String> {
        if self.artboards.is_some()
            || self.timeline.is_some()
            || self.episode.is_some()
            || self.publication.is_some()
            || self.pdf.is_some()
            || self.docs.is_some()
            || self.sculpt.is_some()
        {
            return Err(
                "Sampler readouts require a plain, static Photo canvas without artboards".into(),
            );
        }
        let dimensions = [self.width, self.height];
        if dimensions
            .iter()
            .any(|&n| n.fract() != 0.0 || !(1.0..=f64::from(PNG_MAX_DIMENSION)).contains(&n))
        {
            return Err(
                "Sampler readouts require whole pixel dimensions within the native PNG limit"
                    .into(),
            );
        }
        let size = dimensions.map(|n| n as u32);
        if u64::from(size[0]) * u64::from(size[1]) > PNG_MAX_PIXELS {
            return Err(format!(
                "Sampler readouts require at most {PNG_MAX_PIXELS} canvas pixels"
            ));
        }
        Ok(size)
    }

    fn sampler_pixel(&self, x: f64, y: f64) -> Result<[u32; 2], String> {
        let size = self.sampler_canvas()?;
        let values = [x, y];
        if values
            .iter()
            .zip(size)
            .any(|(&n, limit)| !n.is_finite() || n < 0.0 || n >= f64::from(limit))
        {
            return Err("Sampler point is outside the canvas".into());
        }
        Ok(values.map(|n| n.floor() as u32))
    }

    pub(crate) fn edit_sampler_points(&mut self, edit: SamplerPointEdit) -> Result<(), String> {
        let mut points = self.photo_sampler_points.clone();
        let find = |id: &str| {
            points
                .iter()
                .position(|point| point.id == id)
                .ok_or_else(|| format!("Unknown sampler point {id:?}"))
        };
        match edit {
            SamplerPointEdit::Add { id, x, y } => {
                let pixel = self.sampler_pixel(x, y)?;
                points.push(SamplerPoint { id, pixel });
            }
            SamplerPointEdit::Move { id, x, y } => {
                let index = find(&id)?;
                let pixel = self.sampler_pixel(x, y)?;
                if points[index].pixel == pixel {
                    return Err("Sampler point already occupies that pixel".into());
                }
                points[index].pixel = pixel;
            }
            SamplerPointEdit::Delete { id } => {
                let index = find(&id)?;
                points.remove(index);
            }
            SamplerPointEdit::Clear {} => {
                if points.is_empty() {
                    return Err("There are no sampler points to clear".into());
                }
                points.clear();
            }
        }
        Self::validate_saved_sampler_points(&points)?;
        self.photo_sampler_points = points;
        Ok(())
    }

    /// Reads saved Photo sampler coordinates from the native scale-one composite.
    pub fn read_sampler_points(&self, size: u32) -> Result<Value, String> {
        if !WINDOW_SIZES.contains(&size) {
            return Err("Sampler size must be 1, 3, 5, 11, 31, 51 or 101".into());
        }
        let canvas = self.sampler_canvas()?;
        let inside =
            |point: &SamplerPoint| point.pixel[0] < canvas[0] && point.pixel[1] < canvas[1];
        let pixels = if self.photo_sampler_points.iter().any(inside) {
            let plan = PngPlan::new(self, None, 1, None)?;
            plan.render_pixels(self, None)?
        } else {
            Vec::new()
        };
        let points: Vec<_> = self
            .photo_sampler_points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let sample = inside(point).then(|| sample(&pixels, canvas, point.pixel, size));
                json!({
                    "id":point.id,"number":index+1,
                    "pixel":point.pixel,
                    "center":point.pixel.map(|n| f64::from(n)+0.5),
                    "status":if sample.is_some() {"sampled"} else {"outside_canvas"},
                    "rgba":sample.map(|(rgba,_)| rgba),
                    "sampled_pixels":sample.map_or(0,|(_,count)| count),
                })
            })
            .collect();
        Ok(json!({
            "size":size,"canvas":canvas,"max":MAX_POINTS,"samplers":points,
            "color":"Native scale-one composite, straight RGBA8. Low-alpha color may be quantized by rendering. Edge-clipped windows use alpha-weighted RGB and mean alpha.",
        }))
    }
}

fn sample(pixels: &[u8], [width, height]: [u32; 2], [x, y]: [u32; 2], size: u32) -> ([u8; 4], u32) {
    let radius = size / 2;
    let left = x.saturating_sub(radius);
    let top = y.saturating_sub(radius);
    let right = (x + radius + 1).min(width);
    let bottom = (y + radius + 1).min(height);
    let mut alpha = 0_u32;
    let mut colors = [0_u32; 3];
    let count = (right - left) * (bottom - top);
    for row in top..bottom {
        let start = ((row * width + left) * 4) as usize;
        let end = ((row * width + right) * 4) as usize;
        for p in pixels[start..end].chunks_exact(4) {
            let weight = u32::from(p[3]);
            alpha += weight;
            for (sum, c) in colors.iter_mut().zip(&p[..3]) {
                *sum += weight * u32::from(*c);
            }
        }
    }
    let rgb = if alpha == 0 {
        [0; 3]
    } else {
        colors.map(|sum| ((sum + alpha / 2) / alpha) as u8)
    };
    (
        [rgb[0], rgb[1], rgb[2], ((alpha + count / 2) / count) as u8],
        count,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::png_render::encode_png;

    fn change(edit: Value) -> Value {
        json!({"op":"photo_sampler_point","edit":edit})
    }

    #[test]
    fn alpha_weighted_windows_clip_to_canvas_without_sampling_off_image() {
        let rgba = [
            7, 10, 130, 255, 0, 0, 0, 0, 87, 10, 130, 128, 7, 57, 130, 255, 47, 57, 130, 255, 87,
            57, 130, 255,
        ];
        assert_eq!(sample(&rgba, [3, 2], [0, 0], 3), ([20, 41, 130, 191], 4));
        assert_eq!(sample(&rgba, [3, 2], [1, 0], 3), ([43, 41, 130, 191], 6));
        assert_eq!(sample(&rgba, [3, 2], [2, 0], 1), ([87, 10, 130, 128], 1));
        assert_eq!(sample(&rgba, [3, 2], [1, 0], 1), ([0, 0, 0, 0], 1));
    }

    #[test]
    fn points_reopen_and_follow_composite_edits_without_export_marks() {
        let mut doc = Document::from_png(
            &encode_png(3, 2, [240, 30, 40, 255].repeat(6)).unwrap(),
            "image",
        )
        .unwrap();
        let plain = doc.render_png(None, 1, None).unwrap();
        let add = change(json!({"action":"add","id":"corner","x":2.99,"y":1.0}));
        doc.edit(std::slice::from_ref(&add)).unwrap();
        assert_eq!(doc.render_png(None, 1, None).unwrap(), plain);
        assert!(doc.edit(&[add]).is_err());
        assert!(
            doc.edit(&[change(json!({"action":"move","id":"corner","x":3,"y":0}))])
                .is_err()
        );
        let report = doc.read_sampler_points(1).unwrap();
        assert_eq!(report["samplers"][0]["pixel"], json!([2, 1]));
        assert_eq!(report["samplers"][0]["center"], json!([2.5, 1.5]));
        assert_eq!(report["samplers"][0]["rgba"], json!([240, 30, 40, 255]));
        let encoded = serde_json::to_vec(&doc).unwrap();
        let mut doc: Document = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(doc.read_sampler_points(1).unwrap(), report);
        doc.edit(&[json!({"op":"set","id":"image","visible":false})])
            .unwrap();
        assert_eq!(
            doc.read_sampler_points(1).unwrap()["samplers"][0]["rgba"],
            json!([0, 0, 0, 0])
        );
        doc.width = 2.0;
        let outside = doc.read_sampler_points(1).unwrap();
        assert_eq!(outside["samplers"][0]["status"], "outside_canvas");
        assert!(outside["samplers"][0]["rgba"].is_null());
        doc.edit(&[change(json!({"action":"move","id":"corner","x":0.4,"y":1}))])
            .unwrap();
        assert_eq!(
            doc.read_sampler_points(1).unwrap()["samplers"][0]["pixel"],
            json!([0, 1])
        );
        assert!(doc.read_sampler_points(2).is_err());
        doc.edit(&[change(json!({"action":"clear"}))]).unwrap();
        assert!(doc.inspect().get("photo_sampler_points").is_none());
    }

    #[test]
    fn limits_saved_points_without_affecting_existing_locations() {
        let mut doc = Document::new(10, 10).unwrap();
        let mut edits = Vec::new();
        for n in 0..MAX_POINTS {
            edits.push(change(
                json!({"action":"add","id":format!("point-{n}"),"x":n,"y":0}),
            ));
        }
        doc.edit(&edits).unwrap();
        let initial = doc.read_sampler_points(1).unwrap();
        let extra = change(json!({"action":"add","id":"extra","x":0,"y":0}));
        assert!(doc.edit(&[extra]).is_err());
        assert_eq!(doc.read_sampler_points(1).unwrap(), initial);
        let mut malformed = serde_json::to_value(&doc).unwrap();
        malformed["photo_sampler_points"][0]["pixel"] = json!([PNG_MAX_DIMENSION, 0]);
        assert!(serde_json::from_value::<Document>(malformed).is_err());
    }
}
