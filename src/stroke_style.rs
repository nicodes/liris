use std::{borrow::Cow, fmt::Write};

use serde::{Deserialize, Serialize};

use super::{
    Document, Layer, Shape,
    bounds::parent_transform,
    groups::{Hierarchy, Matrix},
    ink::{self, Profile, StrokeEdge, StrokeLight},
};
pub(super) mod fixed;

/// Maximum entries in a normalized, even-length dash pattern.
pub const MAX_STROKE_DASHES: usize = 64;
const MAX_DASH_WORK: f64 = 131_072.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum StrokeScaling {
    #[default]
    Transform,
    Fixed,
    Uniform,
}

impl StrokeScaling {
    fn is_transform(&self) -> bool {
        *self == Self::Transform
    }
}

pub(super) struct ResolvedStroke<'a> {
    pub(super) width: f64,
    pub(super) style: Cow<'a, StrokeStyle>,
    uniform_factor: Option<f64>,
}

impl ResolvedStroke<'_> {
    pub(super) fn write_svg_style(&self, output: &mut String, public: bool) {
        self.style.write_svg(output);
        if public && !self.style.scaling.is_transform() {
            output.push_str(" vector-effect=\"non-scaling-stroke\"");
            if let Some(factor) = self.uniform_factor {
                let _ = write!(output, " data-liris-stroke-scale=\"{factor}\"");
            }
        }
    }
}

impl Layer {
    pub(super) fn uses_document_stroke(&self) -> bool {
        self.stroke != "none" && !self.stroke_style.scaling.is_transform()
    }

    pub(super) fn resolved_stroke(&self, parent: Matrix) -> Result<ResolvedStroke<'_>, String> {
        let mut stroke = ResolvedStroke {
            width: self.stroke_width,
            style: Cow::Borrowed(&self.stroke_style),
            uniform_factor: None,
        };
        if self.stroke_style.scaling == StrokeScaling::Uniform {
            let [a, b, c, d, ..] = self.stroke_geometry_matrix(parent)?.0;
            let x = a.abs().max(b.abs());
            let y = c.abs().max(d.abs());
            let determinant = ((a / x) * (d / y) - (b / x) * (c / y)).abs();
            let factor = x.sqrt() * y.sqrt() * determinant.sqrt();
            stroke.width *= factor;
            if !(stroke.width.is_finite()
                && stroke.width > 0.0
                && factor > 0.0
                && factor.is_finite())
            {
                return Err(format!(
                    "uniform stroke exceeds the numeric range on layer {:?}",
                    self.id
                ));
            }
            if factor != 1.0
                && (!self.stroke_style.dashes.is_empty() || self.stroke_style.dash_offset != 0.0)
            {
                stroke.style.to_mut().scale(factor)?;
            }
            stroke.uniform_factor = Some(factor);
        }
        Ok(stroke)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct StrokeStyle {
    #[serde(skip_serializing_if = "is_butt")]
    pub(super) cap: Cap,
    #[serde(skip_serializing_if = "is_miter")]
    pub(super) join: Join,
    #[serde(skip_serializing_if = "is_four")]
    pub(super) miter_limit: f64,
    #[serde(
        deserialize_with = "deserialize_dashes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) dashes: Vec<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) dash_offset: f64,
    #[serde(skip_serializing_if = "StrokeScaling::is_transform")]
    pub(super) scaling: StrokeScaling,
    /// The next four settings change the width along the line; see `ink`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) profile: Option<Profile>,
    #[serde(skip_serializing_if = "ink::zero")]
    pub(super) pressure: f64,
    #[serde(skip_serializing_if = "ink::no_seed")]
    pub(super) seed: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) light: Option<StrokeLight>,
    /// A second line on the part of the outline that faces the light.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edge: Option<StrokeEdge>,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
            scaling: StrokeScaling::Transform,
            profile: None,
            pressure: 0.0,
            seed: 0,
            light: None,
            edge: None,
        }
    }
}
fn is_butt(value: &Cap) -> bool {
    *value == Cap::Butt
}
fn is_miter(value: &Join) -> bool {
    *value == Join::Miter
}
fn is_four(value: &f64) -> bool {
    *value == 4.0
}
fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

fn deserialize_dashes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<f64>, D::Error> {
    normalize_dashes(Vec::deserialize(deserializer)?).map_err(serde::de::Error::custom)
}

pub(super) fn normalize_dashes(mut dashes: Vec<f64>) -> Result<Vec<f64>, String> {
    if dashes.len() > MAX_STROKE_DASHES
        || (dashes.len() % 2 == 1 && dashes.len() > MAX_STROKE_DASHES / 2)
    {
        return Err(format!(
            "stroke dash pattern exceeds {MAX_STROKE_DASHES} entries after normalization"
        ));
    }
    if dashes.len() % 2 == 1 {
        dashes.extend_from_within(..);
    }
    validate_dashes(&dashes)?;
    Ok(dashes)
}

fn validate_dashes(dashes: &[f64]) -> Result<(), String> {
    if dashes.is_empty() {
        return Ok(());
    }
    if dashes.len() > MAX_STROKE_DASHES || dashes.len() % 2 == 1 {
        return Err(format!(
            "stroke requires at most {MAX_STROKE_DASHES} even-normalized dash entries"
        ));
    }
    if dashes.iter().any(|&dash| {
        let raster = dash as f32;
        !raster.is_finite() || dash < 0.0 || (dash > 0.0 && raster == 0.0)
    }) {
        return Err(
            "stroke dash lengths must be finite, nonnegative and within raster precision".into(),
        );
    }
    let raster_period: f32 = dashes.iter().map(|&interval| interval as f32).sum();
    if !raster_period.is_finite() || raster_period <= 0.0 {
        return Err("stroke dash pattern must have a positive finite period".into());
    }
    Ok(())
}

impl StrokeStyle {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !self.miter_limit.is_finite() || self.miter_limit < 1.0 {
            return Err("stroke miter limit must be finite and at least 1".into());
        }
        if !self.dash_offset.is_finite() {
            return Err("stroke dash offset must be finite".into());
        }
        validate_dashes(&self.dashes)?;
        self.validate_ink()
    }

    pub(super) fn scale(&mut self, factor: f64) -> Result<(), String> {
        if let Some(edge) = &mut self.edge {
            edge.scale(factor);
        }
        for dash in &mut self.dashes {
            *dash *= factor;
        }
        self.dash_offset *= factor;
        self.validate()
    }

    pub(super) fn write_svg(&self, output: &mut String) {
        match self.cap {
            Cap::Butt => {}
            Cap::Round => output.push_str(" stroke-linecap=\"round\""),
            Cap::Square => output.push_str(" stroke-linecap=\"square\""),
        }
        match self.join {
            Join::Miter => {}
            Join::Round => output.push_str(" stroke-linejoin=\"round\""),
            Join::Bevel => output.push_str(" stroke-linejoin=\"bevel\""),
        }
        if self.miter_limit != 4.0 {
            let _ = write!(output, " stroke-miterlimit=\"{}\"", self.miter_limit);
        }
        if let Some((first, remaining)) = self.dashes.split_first() {
            let _ = write!(output, " stroke-dasharray=\"{first}");
            for dash in remaining {
                let _ = write!(output, " {dash}");
            }
            output.push('"');
        }
        if self.dash_offset != 0.0 {
            let offset = if self.dashes.is_empty() {
                self.dash_offset
            } else {
                let period = self.dashes.iter().sum::<f64>();
                if self.dash_offset.abs() / period > 65_536.0 {
                    self.dash_offset % period
                } else {
                    self.dash_offset
                }
            };
            let _ = write!(output, " stroke-dashoffset=\"{offset}\"");
        }
    }

    pub(super) fn kurbo(&self, width: f64, scale: f64) -> kurbo::Stroke {
        let cap = match self.cap {
            Cap::Butt => kurbo::Cap::Butt,
            Cap::Round => kurbo::Cap::Round,
            Cap::Square => kurbo::Cap::Square,
        };
        let join = match self.join {
            Join::Miter => kurbo::Join::Miter,
            Join::Round => kurbo::Join::Round,
            Join::Bevel => kurbo::Join::Bevel,
        };
        let mut stroke = kurbo::Stroke::new(width)
            .with_caps(cap)
            .with_join(join)
            .with_miter_limit(self.miter_limit);
        let period = self.dashes.iter().sum::<f64>();
        if period > 0.0 {
            let mut dashes: Vec<_> = self.dashes.iter().map(|dash| dash / scale).collect();
            // Kurbo omits zero-length stroked segments. For fit, expand a round
            // or square dot by a negligible line length without changing the period.
            if self.cap != Cap::Butt
                && let Some((longest, length)) = dashes
                    .iter()
                    .copied()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| a.total_cmp(b))
            {
                let increment = (length * 1e-6).min(width * 1e-6);
                let mut total = 0.0;
                for dash in dashes.iter_mut().step_by(2) {
                    if *dash == 0.0 {
                        *dash = increment;
                        total += increment;
                    }
                }
                dashes[longest] -= total;
            }
            stroke = stroke.with_dashes((self.dash_offset % period) / scale, dashes);
        }
        stroke
    }
}

impl Document {
    pub(super) fn validate_dash_work(&self) -> Result<(), String> {
        let mut work = 0.0;
        let hierarchy = self
            .layers
            .iter()
            .any(|layer| layer.uses_document_stroke() && !layer.stroke_style.dashes.is_empty())
            .then(|| Hierarchy::new(self))
            .transpose()?;
        if let Some(hierarchy) = &hierarchy {
            hierarchy.roots(self)?;
        }
        for layer in &self.layers {
            if layer.stroke == "none" || layer.stroke_style.dashes.is_empty() {
                continue;
            }
            let (length, contours, period) = if layer.uses_document_stroke() {
                let parent = hierarchy
                    .as_ref()
                    .map_or(Ok(Matrix::IDENTITY), |hierarchy| {
                        parent_transform(self, hierarchy, &layer.id)
                    })?;
                let stroke = layer.resolved_stroke(parent)?;
                let (length, contours) = fixed_control_length(layer, parent)?;
                (length, contours, stroke.style.dashes.iter().sum::<f64>())
            } else {
                let (length, contours) = match layer.kind {
                    Shape::Rectangle | Shape::Ellipse => (2.0 * (layer.width + layer.height), 1),
                    Shape::Path => control_length(layer),
                    Shape::Raster => continue,
                };
                (
                    length,
                    contours,
                    layer.stroke_style.dashes.iter().sum::<f64>(),
                )
            };
            let intervals = ((length / period).ceil() + contours as f64)
                * layer.stroke_style.dashes.len() as f64;
            work += intervals;
            if !work.is_finite() || work > MAX_DASH_WORK {
                return Err(format!(
                    "stroke dash work exceeds the {MAX_DASH_WORK:.0} interval limit on layer {:?}",
                    layer.id
                ));
            }
        }
        Ok(())
    }
}

fn fixed_control_length(layer: &Layer, parent: Matrix) -> Result<(f64, usize), String> {
    Ok(kurbo_control_length(&layer.fixed_stroke_path(parent)?))
}

pub(super) fn kurbo_control_length(path: &kurbo::BezPath) -> (f64, usize) {
    use kurbo::PathEl;
    let mut length = 0.0;
    let mut contours = 0;
    let mut cursor = kurbo::Point::ORIGIN;
    let mut start = cursor;
    for element in path.elements() {
        let points = match *element {
            PathEl::MoveTo(p) => {
                contours += 1;
                cursor = p;
                start = p;
                [None, None, None]
            }
            PathEl::LineTo(p) => [Some(p), None, None],
            PathEl::QuadTo(a, b) => [Some(a), Some(b), None],
            PathEl::CurveTo(a, b, c) => [Some(a), Some(b), Some(c)],
            PathEl::ClosePath => [Some(start), None, None],
        };
        for point in points.into_iter().flatten() {
            length += cursor.distance(point);
            cursor = point;
        }
    }
    (length, contours)
}

fn control_length(layer: &Layer) -> (f64, usize) {
    let mut length = 0.0;
    let mut cursor = [0.0; 2];
    let mut start = cursor;
    let mut contours = 0;
    for segment in layer.d.as_ref().expect("validated path").segments() {
        match segment.command {
            b'M' => {
                start = [segment.coordinates[0].value, segment.coordinates[1].value];
                cursor = start;
                contours += 1;
            }
            b'Z' => {
                length += (cursor[0] - start[0]).hypot(cursor[1] - start[1]);
                cursor = start;
                contours += 1;
            }
            _ => {
                for pair in segment.coordinates.chunks_exact(2) {
                    let next = [pair[0].value, pair[1].value];
                    length += (next[0] - cursor[0]).hypot(next[1] - cursor[1]);
                    cursor = next;
                }
            }
        }
    }
    (length, contours)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::{Value, json};

    use super::*;
    use crate::AnimationOptions;

    const DOTTED: &str = r##"<svg width="68" height="24"><path id="dots" d="M10 10 L52 10" fill="none" stroke="#246" stroke-width="6" stroke-linecap="round" stroke-dasharray="0 18"/></svg>"##;

    fn alpha(bytes: &[u8], x: usize, y: usize) -> u8 {
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        data[(y * info.width as usize + x) * 4 + 3]
    }

    #[test]
    fn zero_length_round_dashes_render_discrete_dots_and_fit() {
        let mut doc = Document::from_svg(DOTTED).unwrap();
        let png = doc.render_png(None, 1, None).unwrap();
        for x in [10, 28, 46] {
            assert!(alpha(&png, x, 10) > 220, "dot at {x} is absent");
        }
        for x in [17, 36, 53] {
            assert_eq!(alpha(&png, x, 10), 0);
        }
        doc.edit(&[json!({"op":"fit_board","id":"main","target":"dots"})])
            .unwrap();
        let board = &doc.artboards()[0];
        assert!((board.x - 7.0).abs() < 1e-5);
        assert!((board.y - 7.0).abs() < 1e-5);
        assert!((board.width - 42.0).abs() < 1e-5, "{board:?}");
        assert!((board.height - 6.0).abs() < 1e-5);
    }

    #[test]
    fn editable_style_roundtrips_with_inheritance_and_odd_dash_normalization() {
        let svg = r##"<svg width="180" height="80"><g stroke="#789" fill="none" stroke-width="6" stroke-linecap="square"
                style="stroke-linejoin:bevel;stroke-dasharray:11, 4 2;stroke-dashoffset:-6" stroke-miterlimit="8">
                <path id="a" d="M10 28 L52 10 L72 50" />
                <path id="b" d="M12 20 L100 60" style="stroke-linecap:round"/>
            </g></svg>"##;
        let doc = Document::from_svg(svg).unwrap();
        let saved = doc.inspect();
        assert_eq!(
            saved["layers"][0]["stroke_style"],
            json!({
                "cap":"square","join":"bevel","miter_limit":8.0,"dashes":[11.0,4.0,2.0,11.0,4.0,2.0],"dash_offset":-6.0,
            })
        );
        assert_eq!(saved["layers"][1]["stroke_style"]["cap"], "round");
        let reopen = Document::from_svg(&doc.svg().unwrap()).unwrap();
        assert_eq!(reopen.inspect(), saved);
        assert_eq!(
            reopen.render_png(None, 1, None).unwrap(),
            doc.render_png(None, 1, None).unwrap()
        );

        let mut reopened: Document = serde_json::from_value(saved).unwrap();
        reopened
            .edit(&[json!({"op":"set","id":"b","stroke_style":{}})])
            .unwrap();
        assert!(
            reopened.inspect()["layers"][1]
                .get("stroke_style")
                .is_none()
        );
        assert_eq!(
            reopened.inspect()["layers"][0]["stroke_style"]["dash_offset"],
            -6.0
        );
    }

    #[test]
    fn pathological_dash_work_fails_before_edit_commit_svg_or_same_batch_fit() {
        let mut doc = Document::new(180, 80).unwrap();
        let dashed = json!({
            "op":"create","id":"huge","kind":"path","x":0,"y":0,"width":180,"height":80,
            "d":"M0 0 L1000000000 1000000000","fill":"none","stroke":"#123",
            "stroke_style":{"dashes":[0.000001,0.000001]}
        });
        let state = doc.inspect();
        for changes in [
            vec![dashed.clone()],
            vec![
                dashed,
                json!({"op":"fit_board","id":"main","target":"huge"}),
            ],
        ] {
            assert!(doc.edit(&changes).unwrap_err().contains("dash work"));
            assert_eq!(doc.inspect(), state);
        }
        assert!(
            Document::from_svg(
                r##"<svg width="100" height="20">
          <path d="M0 1 L100000000 1" stroke="#000" stroke-dasharray=".0001 .0001" />
        </svg>"##
            )
            .unwrap_err()
            .contains("dash work")
        );
    }

    #[test]
    fn malformed_styles_and_nonvector_targets_are_rejected_atomically() {
        let mut doc = Document::from_svg(DOTTED).unwrap();
        let png = crate::png_render::encode_png(1, 1, vec![0, 0, 0, 255]).unwrap();
        doc.apply_raster(crate::raster::Placement::new(&png, "image", 0.0, 0.0).unwrap())
            .unwrap();
        let before = doc.inspect();
        let invalid: [Value; 8] = [
            json!(null),
            json!({"dashes":[0,0]}),
            json!({"dashes":[2,-1]}),
            json!({"dashes":vec![1;33]}),
            json!({"cap":"capped"}),
            json!({"join":null}),
            json!({"miter_limit":0.9}),
            json!({"unknown":true}),
        ];
        for style in invalid {
            assert!(
                doc.edit(&[json!({"op":"set","id":"dots","stroke_style":style})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        assert!(
            doc.edit(&[json!({"op":"set","id":"image","stroke_style":{}})])
                .is_err()
        );
    }

    #[test]
    fn stroke_styles_animate_and_scale_alongside_boolean_stroke_width() {
        let mut doc = Document::from_svg(DOTTED).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":10,"frames":3}),
            json!({"op":"set_key","id":"dots","frame":0,"x":0}),
            json!({"op":"set_key","id":"dots","frame":2,"x":8}),
        ])
        .unwrap();
        let apng = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        let reader = png::Decoder::new(Cursor::new(&apng)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 3);

        let mut doc = Document::new(70, 40).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"back","kind":"rectangle","x":0,"y":0,"width":20,"height":10}),
            json!({"op":"create","id":"front","kind":"rectangle","x":5,"y":2,"width":20,"height":10,"stroke":"#123",
                   "stroke_width":2,"stroke_style":{"cap":"round","join":"bevel","dashes":[2,3],"dash_offset":-1}}),
            json!({"op":"transform","id":"front","matrix":[2,0,0,2,0,0]}),
            json!({"op":"boolean","mode":"union","id":"result","members":["back","front"]}),
        ]).unwrap();
        let layer = &doc.inspect()["layers"][0];
        assert_eq!(layer["stroke_width"], 4.0);
        assert_eq!(
            layer["stroke_style"],
            json!({"cap":"round","join":"bevel","dashes":[4.0,6.0],"dash_offset":-2.0})
        );
    }
}

#[cfg(test)]
mod fixed_tests;
