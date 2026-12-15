use kurbo::{
    CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg, Point, QuadBez, Vec2,
};
use serde::{Deserialize, Serialize};

use super::{PathData, pay, present};

const MAX_BASELINE_BYTES: usize = 256 * 1024;
const MAX_BASELINE_SEGMENTS: usize = 1024;
const MAX_COORDINATE: f64 = 10_000_000.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Baseline {
    pub(super) d: PathData,
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) offset: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BaselinePatch {
    pub(super) d: PathData,
    #[serde(default, deserialize_with = "present")]
    pub(super) start: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    pub(super) end: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    pub(super) offset: Option<f64>,
}

pub(super) struct BaselinePlan {
    pieces: Vec<Piece>,
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) offset: f64,
}

struct Piece {
    curve: PathSeg,
    start: f64,
    end: f64,
    accuracy: f64,
}

impl BaselinePlan {
    pub(super) fn new(baseline: &Baseline, work: &mut usize) -> Result<Self, String> {
        if !(0.0..1.0).contains(&baseline.start)
            || !(0.0..=1.0).contains(&baseline.end)
            || baseline.start >= baseline.end
        {
            return Err("text baseline requires 0 <= start < end <= 1".into());
        }
        if !baseline.offset.is_finite() || baseline.offset.abs() > MAX_COORDINATE {
            return Err("text baseline offset exceeds the coordinate range".into());
        }
        if baseline.d.as_str().len() > MAX_BASELINE_BYTES {
            return Err("text baseline exceeds the path byte limit".into());
        }
        let segments = baseline.d.segments();
        if segments.len() > MAX_BASELINE_SEGMENTS + 1 {
            return Err(format!(
                "text baseline exceeds {MAX_BASELINE_SEGMENTS} path segments"
            ));
        }
        pay(work, baseline.d.as_str().len())?;
        let mut current = Point::ZERO;
        let mut first = Point::ZERO;
        let mut pieces = Vec::new();
        let mut length = 0.0;
        let mut closed = false;
        for (index, segment) in segments.into_iter().enumerate() {
            if closed || (index != 0 && segment.command == b'M') {
                return Err("text baseline requires a single open or closed path contour".into());
            }
            let mut points = [Point::ZERO; 3];
            for (target, pair) in points.iter_mut().zip(segment.coordinates.chunks_exact(2)) {
                let [x, y] = [pair[0].value, pair[1].value];
                if !x.is_finite() || !y.is_finite() || x.abs().max(y.abs()) > MAX_COORDINATE {
                    return Err("text baseline path exceeds the coordinate range".into());
                }
                *target = Point::new(x, y);
            }
            let curve = match segment.command {
                b'M' => {
                    current = points[0];
                    first = current;
                    continue;
                }
                b'L' => PathSeg::Line(Line::new(current, points[0])),
                b'Q' => PathSeg::Quad(QuadBez::new(current, points[0], points[1])),
                b'C' => PathSeg::Cubic(CubicBez::new(current, points[0], points[1], points[2])),
                b'Z' => {
                    closed = true;
                    PathSeg::Line(Line::new(current, first))
                }
                _ => unreachable!("validated path segment"),
            };
            current = curve.end();
            let local_scale = points
                .iter()
                .take(segment.coordinates.len() / 2)
                .map(|point| (*point - curve.start()).length())
                .fold(0.0, f64::max);
            let accuracy = (local_scale * 1e-9).max(1e-6);
            pay(
                work,
                if matches!(curve, PathSeg::Line(_)) {
                    1
                } else {
                    64
                },
            )?;
            let distance = curve.arclen(accuracy);
            if distance > 0.0 && length + distance > length {
                pieces.push(Piece {
                    curve,
                    start: length,
                    end: length + distance,
                    accuracy,
                });
                length += distance;
            }
        }
        if pieces.is_empty() || !length.is_finite() {
            return Err("text baseline must have a finite positive length".into());
        }
        let start = baseline.start * length;
        let end = baseline.end * length;
        if end <= start {
            return Err("text baseline range is below coordinate precision".into());
        }
        Ok(Self {
            pieces,
            start,
            end,
            offset: baseline.offset,
        })
    }

    pub(super) fn sample(&self, distance: f64, work: &mut usize) -> Result<(Point, Vec2), String> {
        let index = self
            .pieces
            .partition_point(|piece| piece.end < distance)
            .min(self.pieces.len() - 1);
        let Piece {
            curve,
            start,
            end,
            accuracy,
        } = self.pieces[index];
        let within = (distance - start).clamp(0.0, end - start);
        let t = if matches!(curve, PathSeg::Line(_)) {
            pay(work, 1)?;
            within / (end - start)
        } else {
            pay(work, 96)?;
            curve.inv_arclen(within, accuracy)
        };
        let point = curve.eval(t);
        let tangent = match curve {
            PathSeg::Line(line) => line.deriv().eval(t).to_vec2(),
            PathSeg::Quad(quad) => quad.deriv().eval(t).to_vec2(),
            PathSeg::Cubic(cubic) => cubic.deriv().eval(t).to_vec2(),
        };
        let length = tangent.length();
        if length > 1e-12 && length.is_finite() {
            return Ok((point, tangent / length));
        }
        // Degenerate endpoint derivatives occur in valid Béziers. Prefer
        // the forward direction when a cusp has two distinct tangents.
        for delta in [1e-5, 1e-3, 0.05] {
            let probes = [
                curve.eval((t + delta).min(1.0)) - point,
                point - curve.eval((t - delta).max(0.0)),
            ];
            for tangent in probes {
                let length = tangent.length();
                if length > 1e-12 && length.is_finite() {
                    return Ok((point, tangent / length));
                }
            }
        }
        Err("cannot determine a tangent for the text baseline".into())
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use resvg::tiny_skia::Pixmap;
    use serde_json::{Value, json};

    use crate::{Document, typography::font_fixture};

    fn path(d: &str) -> Document {
        let mut doc = Document::new(220, 120).unwrap();
        doc.edit(&[json!({
            "op":"create","kind":"path","id":"guide","x":5,"y":8,"width":160,"height":96,
            "d":d,"stroke":"#039","stroke_width":2
        })])
        .unwrap();
        doc
    }

    fn conversion(text: &str) -> Value {
        json!({
            "op":"text_on_path","id":"guide","text":text,"size":20,
            "font_data":STANDARD.encode(font_fixture::synthetic_ttf())
        })
    }

    #[test]
    fn straight_baseline_keeps_the_original_view_and_uses_exact_outline_positions() {
        let mut doc = path("M10 40 L130 40");
        doc.edit(&[conversion("AB")]).unwrap();
        let state = doc.inspect();
        let layer = &state["layers"][0];
        assert_eq!(
            layer["typography"]["baseline"],
            json!({"d":"M10 40 L130 40","start":0.0,"end":1.0,"offset":0.0})
        );
        assert_eq!(layer["typography"]["overflow"], false);
        assert_eq!(layer["view_width"], 160.0);
        assert_eq!(layer["view_height"], 96.0);
        assert_eq!(layer["fill"], "#000000");
        assert_eq!(layer["stroke"], "none");
        let bounds = doc.bounds("guide").unwrap();
        assert_eq!(
            [bounds.x, bounds.y, bounds.width, bounds.height],
            [15.0, 34.0, 22.0, 14.0]
        );
        doc.edit(&[
            json!({"op":"set_text","id":"guide","align":"right",
                "baseline":{"d":"M10 40 L130 40","start":0.25,"end":0.75,"offset":7}}),
            json!({"op":"set_text","id":"guide","baseline":{"d":"M20 38 L140 38"}}),
        ])
        .unwrap();
        let state = doc.inspect();
        assert_eq!(
            state["layers"][0]["typography"]["baseline"],
            json!({"d":"M20 38 L140 38","start":0.25,"end":0.75,"offset":7.0})
        );
        let bounds = doc.bounds("guide").unwrap();
        assert_eq!(
            [bounds.x, bounds.y, bounds.width, bounds.height],
            [89.0, 39.0, 22.0, 14.0]
        );
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), state);
        let svg = doc.svg().unwrap();
        doc.edit(&[json!({"op":"outline_text","id":"@selection"})])
            .unwrap();
        assert_eq!(doc.svg().unwrap(), svg);
        assert!(doc.inspect()["layers"][0].get("typography").is_none());
    }

    #[test]
    fn overflow_requires_full_advances_and_keeps_style_for_later_reshaping() {
        for align in ["left", "center", "right"] {
            let mut doc = path("M10 40 L19 40");
            doc.edit(&[
                conversion("AB"),
                json!({"op":"set_text","id":"guide","align":align}),
                json!({"op":"set","id":"guide","stroke":"#00ff00","stroke_width":6,
                    "stroke_style":{"cap":"round"}}),
            ])
            .unwrap();
            let state = doc.inspect();
            assert_eq!(state["layers"][0]["typography"]["overflow"], true);
            assert_eq!(state["layers"][0]["typography"]["empty"], true);
            assert!(
                serde_json::to_value(&doc).unwrap()["layers"][0]["typography"]
                    .get("empty")
                    .is_none()
            );
            let image = Pixmap::decode_png(&doc.render_png(None, 1, None).unwrap()).unwrap();
            assert!(image.pixels().iter().all(|pixel| pixel.alpha() == 0));
            doc.edit(&[json!({"op":"set_text","id":"guide","baseline":{"d":"M10 40 L31 40"}})])
                .unwrap();
            let bounds = doc.bounds("guide").unwrap();
            assert_eq!([bounds.x, bounds.y, bounds.width], [15.0, 34.0, 8.0]);
            assert_eq!(doc.inspect()["layers"][0]["stroke"], "#00ff00");
            doc.edit(&[json!({"op":"set_text","id":"guide","baseline":{"d":"M10 40 L110 40"}})])
                .unwrap();
            assert_eq!(doc.inspect()["layers"][0]["typography"]["overflow"], false);
        }
    }

    #[test]
    fn handles_closed_and_reversed_baselines_and_rejects_invalid_edits_atomically() {
        let mut doc = path("M100 50 L0 50");
        doc.edit(&[
            conversion("A"),
            json!({"op":"set_text","id":"guide",
            "baseline":{"d":"M100 50 L0 50","offset":5}}),
        ])
        .unwrap();
        let bounds = doc.bounds("guide").unwrap();
        assert_eq!(
            [bounds.x, bounds.y, bounds.width, bounds.height],
            [97.0, 53.0, 8.0, 14.0]
        );
        doc.edit(&[json!({"op":"set_text","id":"guide",
            "baseline":{"d":"M120 40 Q130 40 140 50 L130 75 L120 80 Z","start":0.2,"end":0.9}})])
            .unwrap();
        assert_eq!(doc.inspect()["layers"][0]["typography"]["overflow"], false);
        let original = doc.inspect();
        for edit in [
            json!({"op":"set_text","id":"guide","text":"A\nB"}),
            json!({"op":"set_text","id":"guide","baseline":{"d":"M10 10 L20 20 M5 5 L8 9"}}),
            json!({"op":"set_text","id":"guide","baseline":{"d":"M10 10 L10 10"}}),
            json!({"op":"set_text","id":"guide","baseline":{"d":"M10 10 L20 20","start":0.9}}),
            json!({"op":"set_text","id":"guide","baseline":{"d":"M10 10 L20 20","offset":1e300}}),
            conversion("A"),
        ] {
            assert!(doc.edit(std::slice::from_ref(&edit)).is_err(), "{edit}");
            assert_eq!(doc.inspect(), original);
        }
    }

    #[test]
    fn an_empty_path_text_mask_hides_its_group_and_has_no_painted_fit() {
        let mut doc = path("M10 40 L19 40");
        doc.edit(&[
            conversion("AB"),
            json!({"op":"create","kind":"rectangle","id":"paint","x":8,"y":8,"width":80,"height":80}),
            json!({"op":"group","id":"clipped","members":["guide","paint"]}),
            json!({"op":"clip","id":"clipped","mask":"guide"}),
            json!({"op":"set","id":"guide","stroke":"#ff0000","stroke_width":8,"stroke_style":{"cap":"round"}}),
        ])
        .unwrap();
        let image = Pixmap::decode_png(&doc.render_png(None, 1, None).unwrap()).unwrap();
        assert!(image.pixels().iter().all(|pixel| pixel.alpha() == 0));
        assert!(
            doc.edit(&[json!({"op":"fit_board","id":"main","target":"clipped"})])
                .is_err()
        );
    }
}
