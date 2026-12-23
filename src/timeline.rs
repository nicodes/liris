use std::collections::HashSet;

pub(crate) mod markers;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{AUDIO_MAX_END, Document, Layer, Matrix, Shape, present};

mod audio_keys;
mod point_track;
pub(crate) mod scene_detection;
pub use point_track::{
    POINT_TRACK_MAX_FRAMES, PointTrackApplication, PointTrackOptions, PointTrackPlan,
    PointTrackRequest,
};
pub(crate) mod captions;
pub(crate) mod clip_grade;
pub(crate) mod cuts;
pub(crate) mod grade_library;
pub(crate) mod paste_attributes;
mod paste_keys;
pub use paste_attributes::VideoAttributePaste;
pub use paste_keys::{VideoKeyPaste, VideoKeyPasteReport};
mod reverse_keys;
pub use reverse_keys::{VideoKeyReverse, VideoKeyReverseReport};
pub(crate) mod frame_hold;
pub(crate) mod replace_picture;
mod source_frames;
pub use audio_keys::{
    AUDIO_KEY_MAX_FRAMES, AudioKeyChannel, AudioKeyFrame, AudioKeyOptions, AudioKeyPlan,
    AudioKeyProperty, AudioKeyRequest,
};
pub(crate) use cuts::JoinThroughEdit;
mod keep_area;
pub(crate) mod level_controls;
pub use level_controls::{
    LevelCapture, LevelControl, LevelControlEdit, LevelLink, LevelProperty, MAX_LEVEL_CONTROL_ROWS,
    MAX_LEVEL_CONTROLS,
};
pub(crate) mod clip_labels;
mod lanes;
mod navigation;
pub use navigation::{VideoSeekMatch, VideoSeekOptions, VideoSeekResult, VideoSeekTarget};
pub(crate) mod multicam;
pub(crate) mod saved_tracks;
pub(crate) mod symbols;
pub use saved_tracks::{VIDEO_MAX_TRACKS_PER_KIND, VIDEO_TRACK_MAX_NAME_CHARS};
pub(crate) mod controller;
pub(crate) mod expression;
mod motion_path;
pub(crate) mod motion_scene;
mod shift_keys;
pub(crate) mod velocity;
pub(crate) use motion_path::{MotionPathEdit, sample_blend_spine};
pub use shift_keys::{DrawKeyShift, DrawKeyShiftReport, MAX_SHIFT_DRAW_KEYS};
mod shape;
pub(crate) use lanes::VideoLane;
pub(crate) use shape::{HintEdit, HintSide};
pub(super) use shape::{ShapeCache, ShapeKey};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RippleEdge {
    In,
    Out,
}

/// Inclusive timeline frames and their corresponding half-open PCM sample range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VideoAudioRange {
    pub from: u32,
    pub to: u32,
    pub start: u32,
    pub end: u32,
    pub sample_rate: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Timeline {
    pub(super) fps: f64,
    pub(super) frames: u32,
}

/// The rational movie clock computed from the saved timeline rate.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct TimelineClock {
    pub numerator: u32,
    pub denominator: u32,
}

pub(super) fn deserialize_fps<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<f64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Input {
        Number(f64),
        Text(String),
    }

    match Input::deserialize(deserializer)? {
        Input::Number(rate) => Ok(rate),
        Input::Text(text) => parse_fps(&text).map_err(serde::de::Error::custom),
    }
}

fn parse_fps(text: &str) -> Result<f64, &'static str> {
    let text = text.trim();
    if let Some((numerator, denominator)) = text.split_once('/') {
        fn component(text: &str) -> Option<u64> {
            let text = text.trim();
            if !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            text.parse::<u64>().ok().filter(|&value| value > 0)
        }
        let (Some(numerator), Some(denominator)) = (component(numerator), component(denominator))
        else {
            return Err("Frame rate requires two positive integers separated by /.");
        };
        if numerator < denominator || u128::from(numerator) > 240 * u128::from(denominator) {
            return Err("timeline fps must be finite and between 1 and 240");
        }
        return Ok(numerator as f64 / denominator as f64);
    }
    text.parse::<serde_json::Number>()
        .ok()
        .and_then(|number| number.as_f64())
        .ok_or("Frame rate requires a decimal or a positive integer fraction.")
}

impl Document {
    /// The number of frames of the timeline.
    pub fn timeline_frames(&self) -> Option<u32> {
        self.timeline.map(|timeline| timeline.frames)
    }

    pub fn timeline_fps(&self) -> Option<f64> {
        self.timeline.map(|timeline| timeline.fps)
    }

    /// The options of `set-timeline` for a timeline of this length at the same rate.
    pub fn timeline_options(&self, frames: u32) -> Option<String> {
        self.timeline.map(|timeline| timeline.options(frames))
    }

    /// Returns the movie clock used for the current saved frame rate.
    pub fn timeline_clock(&self) -> Option<TimelineClock> {
        let (numerator, denominator) = crate::animation_export::frame_rate(self.timeline?.fps);
        Some(TimelineClock {
            numerator,
            denominator,
        })
    }
}

pub(super) const MAX_TIMELINE_FRAMES: u32 = 1_000_000;

impl Timeline {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1.0..=240.0).contains(&self.fps) {
            return Err("timeline fps must be finite and between 1 and 240".into());
        }
        if !(1..=MAX_TIMELINE_FRAMES).contains(&self.frames) {
            return Err("timeline frame count must be between 1 and 1,000,000".into());
        }
        Ok(())
    }

    pub(super) fn require_frame(self, frame: u32) -> Result<(), String> {
        if frame >= self.frames {
            return Err(format!(
                "frame {frame} is outside the timeline (0–{}). To make it longer, use set-timeline {}",
                self.frames - 1,
                self.options(frame.saturating_add(1))
            ));
        }
        Ok(())
    }

    fn options(self, frames: u32) -> String {
        let (numerator, denominator) = crate::animation_export::frame_rate(self.fps);
        let rate = if denominator == 1 {
            numerator.to_string()
        } else {
            format!("{numerator}/{denominator}")
        };
        format!("--fps {rate} --frames {frames}")
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LayerSpan {
    pub(super) start: u32,
    pub(super) end: u32,
}

impl LayerSpan {
    pub(crate) fn validate(self, timeline: Timeline) -> Result<(), String> {
        if self.start >= self.end || self.end > timeline.frames {
            return Err(format!(
                "layer span must have start < end within 0..={}",
                timeline.frames
            ));
        }
        Ok(())
    }

    pub(super) fn contains(self, frame: u32) -> bool {
        self.start <= frame && frame < self.end
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum TimingCurve {
    Preset(EasingPreset),
    Cubic([f64; 4]),
    Points(ProgressCurve),
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum EasingPreset {
    Linear,
    Hold,
    EaseIn,
    EaseOut,
    EaseInOut,
    BackIn,
    BackOut,
    BackInOut,
    BounceOut,
    Spring,
}

const MAX_PROGRESS_POINTS: usize = 8;
/// How far a curve may go before its start (0) and past its end (1).
const PROGRESS_LIMITS: std::ops::RangeInclusive<f64> = -1.0..=2.0;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProgressCurve {
    points: Box<[[f64; 2]]>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    handles: Option<Box<[[[f64; 2]; 2]]>>,
}

impl ProgressCurve {
    fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_PROGRESS_POINTS).contains(&self.points.len()) {
            return Err(format!(
                "an easing curve needs 1 to {MAX_PROGRESS_POINTS} interior points"
            ));
        }
        let mut previous = 0.0;
        for &[time, progress] in &self.points {
            if !(previous < time && time < 1.0 && PROGRESS_LIMITS.contains(&progress)) {
                return Err("easing points need strictly increasing times inside (0, 1) and progress from -1 to 2".into());
            }
            previous = time;
        }
        if let Some(handles) = &self.handles {
            if handles.len() != self.points.len() + 1 {
                return Err(
                    "Easing needs one outgoing and incoming handle pair per segment".into(),
                );
            }
            let mut from = 0.0;
            let ends = self
                .points
                .iter()
                .map(|point| point[0])
                .chain(std::iter::once(1.0));
            for (to, &[[x1, y1], [x2, y2]]) in ends.zip(handles.iter()) {
                if !(from <= x1
                    && x1 <= x2
                    && x2 <= to
                    && PROGRESS_LIMITS.contains(&y1)
                    && PROGRESS_LIMITS.contains(&y2))
                {
                    return Err("Easing handle times must be ordered within their segment and progress must be from -1 to 2".into());
                }
                from = to;
            }
        }
        Ok(())
    }

    fn progress_values(&self) -> impl Iterator<Item = f64> {
        self.points
            .iter()
            .chain(
                self.handles
                    .iter()
                    .flat_map(|segments| segments.iter())
                    .flatten(),
            )
            .map(|point| point[1])
    }

    fn at(&self, time: f64) -> f64 {
        if time == 0.0 {
            return 0.0;
        }
        let index = self.points.partition_point(|point| point[0] < time);
        let [from, start] = index.checked_sub(1).map_or([0.0, 0.0], |i| self.points[i]);
        let [to, end] = self.points.get(index).copied().unwrap_or([1.0, 1.0]);
        if time == to {
            return end;
        }
        let duration = to - from;
        let time = (time - from) / duration;
        let Some(handles) = &self.handles else {
            return (end - start).mul_add(time, start);
        };
        let [[time1, progress1], [time2, progress2]] = handles[index];
        let unit1 = (time1 - from) / duration;
        let unit2 = (time2 - from) / duration;
        let parameter = cubic_time(time, unit1, unit2);
        let at = |a: f64, b: f64| (b - a).mul_add(parameter, a);
        let (a, b, c) = (
            at(start, progress1),
            at(progress1, progress2),
            at(progress2, end),
        );
        at(at(a, b), at(b, c)).clamp(
            start.min(end).min(progress1).min(progress2),
            start.max(end).max(progress1).max(progress2),
        )
    }
}

impl TimingCurve {
    fn is_linear_preset(&self) -> bool {
        matches!(self, Self::Preset(EasingPreset::Linear))
    }

    pub(super) fn is_hold(&self) -> bool {
        matches!(self, Self::Preset(EasingPreset::Hold))
    }

    /// The progress values that bound the curve, without 0 and 1 themselves.
    fn progress_values(&self) -> Vec<f64> {
        match self {
            Self::Points(curve) => curve.progress_values().collect(),
            // The first swing is the widest. See `spring`.
            Self::Preset(EasingPreset::Spring) => vec![1.2],
            _ => self
                .controls()
                .map_or(Vec::new(), |[_, first, _, second]| vec![first, second]),
        }
    }

    /// Whether the value can leave the range between the two keys.
    fn overshoots(&self) -> bool {
        self.progress_values()
            .iter()
            .any(|progress| !(0.0..=1.0).contains(progress))
    }

    /// Checks a curve for a value that must stay between its two keys, such as a shape.
    fn require_no_overshoot(&self, subject: &str) -> Result<(), String> {
        if matches!(self, Self::Points(_)) || self.overshoots() {
            return Err(format!(
                "{subject} cannot go past its keys: use a curve with progress from 0 to 1, not points, back or spring"
            ));
        }
        Ok(())
    }

    fn validate(&self, name: &str) -> Result<(), String> {
        match self {
            Self::Preset(_) => Ok(()),
            Self::Points(points) => points.validate(),
            Self::Cubic([x1, y1, x2, y2]) => {
                if ![x1, x2].iter().all(|time| (0.0..=1.0).contains(*time)) {
                    return Err(format!(
                        "keyframe {name} easing [x1,y1,x2,y2] needs times x1 and x2 from 0 to 1"
                    ));
                }
                if ![y1, y2]
                    .iter()
                    .all(|progress| PROGRESS_LIMITS.contains(*progress))
                {
                    return Err(format!(
                        "keyframe {name} easing [x1,y1,x2,y2] needs progress y1 and y2 from -1 to 2"
                    ));
                }
                Ok(())
            }
        }
    }

    fn controls(&self) -> Option<[f64; 4]> {
        match self {
            Self::Preset(
                EasingPreset::Linear
                | EasingPreset::Hold
                | EasingPreset::BounceOut
                | EasingPreset::Spring,
            )
            | Self::Points(_) => None,
            Self::Preset(EasingPreset::BackIn) => Some([0.36, 0.0, 0.66, -0.56]),
            Self::Preset(EasingPreset::BackOut) => Some([0.34, 1.56, 0.64, 1.0]),
            Self::Preset(EasingPreset::BackInOut) => Some([0.68, -0.6, 0.32, 1.6]),
            Self::Preset(EasingPreset::EaseIn) => Some([1.0 / 3.0, 0.0, 5.0 / 6.0, 5.0 / 6.0]),
            Self::Preset(EasingPreset::EaseOut) => Some([1.0 / 6.0, 1.0 / 6.0, 2.0 / 3.0, 1.0]),
            Self::Preset(EasingPreset::EaseInOut) => Some([1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0]),
            Self::Cubic(controls) => Some(*controls),
        }
    }

    fn eased(&self, time: f64) -> Option<f64> {
        if let Self::Points(curve) = self {
            return Some(curve.at(time));
        }
        match self {
            Self::Preset(EasingPreset::BounceOut) => return Some(bounce_out(time)),
            Self::Preset(EasingPreset::Spring) => return Some(spring(time)),
            _ => {}
        }
        let [x1, y1, x2, y2] = self.controls()?;
        if x1 == y1 && x2 == y2 {
            return None;
        }
        Some(unit_cubic(cubic_time(time, x1, x2), y1, y2))
    }
}

/// Falls to the end and bounces three times, each time lower.
fn bounce_out(time: f64) -> f64 {
    let (centre, floor) = if time < 1.0 / 2.75 {
        (0.0, 0.0)
    } else if time < 2.0 / 2.75 {
        (1.5 / 2.75, 0.75)
    } else if time < 2.5 / 2.75 {
        (2.25 / 2.75, 0.9375)
    } else {
        (2.625 / 2.75, 0.984_375)
    };
    let time = time - centre;
    (7.5625 * time).mul_add(time, floor)
}

/// A damped swing: 18 percent past the end, then 3 percent short, then still.
fn spring(time: f64) -> f64 {
    // One and three quarters of a turn end on a zero of the cosine, so the curve ends at 1.
    1.0 - (-6.0 * time).exp() * (std::f64::consts::PI * 3.5 * time).cos()
}

fn unit_cubic(t: f64, a: f64, b: f64) -> f64 {
    let u = 1.0 - t;
    t * (3.0 * u * (u * a + t * b) + t * t)
}

fn cubic_time(time: f64, x1: f64, x2: f64) -> f64 {
    // Unit-square controls yield a monotone time coordinate even if x1 > x2.
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..52 {
        let mid = (lo + hi) * 0.5;
        let x = unit_cubic(mid, x1, x2);
        if x == time {
            return mid;
        }
        if x < time {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

fn omit_curve(value: &Option<TimingCurve>) -> bool {
    value.as_ref().is_none_or(TimingCurve::is_linear_preset)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyEasing {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    x: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    y: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    opacity: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    rotation: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    scale_x: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    scale_y: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    anchor_x: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    anchor_y: Option<TimingCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_curve"
    )]
    shape: Option<TimingCurve>,
}

fn omit_easing(easing: &Option<Box<KeyEasing>>) -> bool {
    easing.as_deref().is_none_or(|easing| {
        KeyProperty::ALL
            .into_iter()
            .all(|property| omit_curve(property.curve(easing)))
            && omit_curve(&easing.shape)
    })
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Keyframe {
    pub(super) frame: u32,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) x: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) y: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) opacity: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) rotation: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) scale_x: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) scale_y: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) anchor_x: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) anchor_y: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) shape: Option<ShapeKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) hints: Vec<shape::Hint>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) motion_path: Option<motion_path::MotionPath>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "omit_easing"
    )]
    pub(super) easing: Option<Box<KeyEasing>>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum KeyProperty {
    X,
    Y,
    Opacity,
    Rotation,
    ScaleX,
    ScaleY,
    AnchorX,
    AnchorY,
    Shape,
}

impl KeyProperty {
    pub(super) const ALL: [Self; 8] = [
        Self::X,
        Self::Y,
        Self::Opacity,
        Self::Rotation,
        Self::ScaleX,
        Self::ScaleY,
        Self::AnchorX,
        Self::AnchorY,
    ];

    const MOTION: [Self; 5] = [
        Self::Rotation,
        Self::ScaleX,
        Self::ScaleY,
        Self::AnchorX,
        Self::AnchorY,
    ];

    pub(super) fn get(self, key: &Keyframe) -> Option<f64> {
        match self {
            Self::X => key.x,
            Self::Y => key.y,
            Self::Opacity => key.opacity,
            Self::Rotation => key.rotation,
            Self::ScaleX => key.scale_x,
            Self::ScaleY => key.scale_y,
            Self::AnchorX => key.anchor_x,
            Self::AnchorY => key.anchor_y,
            Self::Shape => None,
        }
    }

    fn curve(self, easing: &KeyEasing) -> &Option<TimingCurve> {
        match self {
            Self::X => &easing.x,
            Self::Y => &easing.y,
            Self::Opacity => &easing.opacity,
            Self::Rotation => &easing.rotation,
            Self::ScaleX => &easing.scale_x,
            Self::ScaleY => &easing.scale_y,
            Self::AnchorX => &easing.anchor_x,
            Self::AnchorY => &easing.anchor_y,
            Self::Shape => &easing.shape,
        }
    }

    fn curve_mut(self, easing: &mut KeyEasing) -> &mut Option<TimingCurve> {
        match self {
            Self::X => &mut easing.x,
            Self::Y => &mut easing.y,
            Self::Opacity => &mut easing.opacity,
            Self::Rotation => &mut easing.rotation,
            Self::ScaleX => &mut easing.scale_x,
            Self::ScaleY => &mut easing.scale_y,
            Self::AnchorX => &mut easing.anchor_x,
            Self::AnchorY => &mut easing.anchor_y,
            Self::Shape => &mut easing.shape,
        }
    }

    pub(super) fn easing(self, key: &Keyframe) -> Option<&TimingCurve> {
        key.easing
            .as_deref()
            .and_then(|easing| self.curve(easing).as_ref())
    }

    fn name(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Opacity => "opacity",
            Self::Rotation => "rotation",
            Self::ScaleX => "scale_x",
            Self::ScaleY => "scale_y",
            Self::AnchorX => "anchor_x",
            Self::AnchorY => "anchor_y",
            Self::Shape => "shape",
        }
    }

    fn target(self, key: &mut Keyframe) -> &mut Option<f64> {
        match self {
            Self::X => &mut key.x,
            Self::Y => &mut key.y,
            Self::Opacity => &mut key.opacity,
            Self::Rotation => &mut key.rotation,
            Self::ScaleX => &mut key.scale_x,
            Self::ScaleY => &mut key.scale_y,
            Self::AnchorX => &mut key.anchor_x,
            Self::AnchorY => &mut key.anchor_y,
            Self::Shape => unreachable!("shape is not a numeric channel"),
        }
    }
}

impl Keyframe {
    fn is_empty(&self) -> bool {
        self.shape.is_none()
            && self.motion_path.is_none()
            && KeyProperty::ALL
                .iter()
                .all(|property| property.get(self).is_none())
    }

    fn validate(&self, layer: &Layer) -> Result<(), String> {
        if self.is_empty() {
            return Err("a keyframe must set at least one supported property".into());
        }
        if self.shape.is_some()
            && (matches!(layer.kind, Shape::Raster)
                || layer.typography.is_some()
                || layer.gradient.is_some())
        {
            return Err(
                "shape keys require an ordinary vector layer without gradient or editable text"
                    .into(),
            );
        }
        if matches!(layer.fill_rule, crate::FillRule::Evenodd)
            && self.shape.as_ref().is_some_and(ShapeKey::is_compound)
        {
            return Err("compound shape keys require the nonzero fill rule".into());
        }
        self.validate_channels(
            layer.width,
            layer.height,
            matches!(layer.kind, Shape::Raster),
        )
    }

    /// A group has no outline or size of its own: its keys place, turn, scale and fade its members.
    fn validate_on_group(&self) -> Result<(), String> {
        if self.shape.is_some() || self.motion_path.is_some() || !self.hints.is_empty() {
            return Err(
                "a group takes position, rotation, scale, anchor and opacity keys; put shape keys and motion paths on its layers"
                    .into(),
            );
        }
        if self.is_empty() {
            return Err("a keyframe must set at least one supported property".into());
        }
        self.validate_channels(0.0, 0.0, false)
    }

    fn validate_channels(&self, width: f64, height: f64, raster: bool) -> Result<(), String> {
        for property in KeyProperty::ALL.into_iter().chain([KeyProperty::Shape]) {
            if let Some(curve) = property.easing(self) {
                let name = property.name();
                let missing = if matches!(property, KeyProperty::Shape) {
                    self.shape.is_none()
                } else {
                    property.get(self).is_none()
                };
                if missing {
                    return Err(format!("keyframe easing requires an existing {name} key"));
                }
                curve.validate(name)?;
                if matches!(property, KeyProperty::Shape) {
                    curve.require_no_overshoot("a shape tween")?;
                }
            }
        }
        for (name, value) in [
            ("rotation", self.rotation),
            ("scale_x", self.scale_x),
            ("scale_y", self.scale_y),
            ("anchor_x", self.anchor_x),
            ("anchor_y", self.anchor_y),
        ] {
            if value.is_some_and(|value| !value.is_finite()) {
                return Err(format!("keyframe {name} must be finite"));
            }
        }
        if self
            .opacity
            .is_some_and(|opacity| !(0.0..=1.0).contains(&opacity))
        {
            return Err("keyframe opacity must be between 0 and 1".into());
        }
        for (property, value, length) in [("x", self.x, width), ("y", self.y, height)] {
            if let Some(value) = value
                && !position_fits(value, length, raster)
            {
                return Err(format!(
                    "keyframe {property} exceeds the layer coordinate range"
                ));
            }
        }
        Ok(())
    }

    fn merge(&mut self, incoming: Self) {
        for property in KeyProperty::ALL {
            if let Some(value) = property.get(&incoming) {
                *property.target(self) = Some(value);
            }
            if let Some(curve) = property.easing(&incoming).cloned() {
                let easing = self.easing.get_or_insert_with(Default::default);
                *property.curve_mut(easing) = Some(curve);
            }
        }
        if let Some(curve) = KeyProperty::Shape.easing(&incoming).cloned() {
            self.easing.get_or_insert_with(Default::default).shape = Some(curve);
        }
        if incoming.shape.is_some() {
            self.shape = incoming.shape;
        }
    }

    fn clear_linear_easing(&mut self) {
        if let Some(easing) = &mut self.easing {
            for property in KeyProperty::ALL.into_iter().chain([KeyProperty::Shape]) {
                let curve = property.curve_mut(easing);
                if omit_curve(curve) {
                    *curve = None;
                }
            }
        }
        if omit_easing(&self.easing) {
            self.easing = None;
        }
    }

    fn remove(&mut self, property: KeyProperty) -> Result<(), String> {
        let name = property.name();
        let missing = if matches!(property, KeyProperty::Shape) {
            self.shape.take().is_none()
        } else {
            property.target(self).take().is_none()
        };
        if missing {
            return Err(format!("keyframe {} has no {name} key", self.frame));
        }
        if let Some(easing) = &mut self.easing {
            *property.curve_mut(easing) = None;
        }
        if omit_easing(&self.easing) {
            self.easing = None;
        }
        Ok(())
    }
}

fn position_fits(value: f64, length: f64, raster: bool) -> bool {
    let end = value + length;
    value.is_finite() && end.is_finite() && (!raster || end > value)
}

fn interpolate_position(a: f64, b: f64, t: f64) -> f64 {
    if a.is_sign_negative() == b.is_sign_negative() {
        (b - a).mul_add(t, a)
    } else {
        a.mul_add(1.0 - t, b * t)
    }
}

fn validate_progress_segments(
    id: &str,
    keyframes: &[Keyframe],
    [width, height]: [f64; 2],
    raster: bool,
) -> Result<(), String> {
    for (property, length) in [(KeyProperty::X, width), (KeyProperty::Y, height)] {
        let mut keys = keyframes
            .iter()
            .filter_map(|key| property.get(key).map(|value| (key, value)));
        let Some(mut from) = keys.next() else {
            continue;
        };
        for to in keys {
            if let Some(curve) = property.easing(from.0) {
                // The whole Bézier leg stays within the hull of knots and handles.
                for progress in curve.progress_values() {
                    if !position_fits(interpolate_position(from.1, to.1, progress), length, raster)
                    {
                        return Err(format!(
                            "keyframe {} on layer {id:?}: {} easing exceeds the layer coordinate range",
                            from.0.frame,
                            property.name()
                        ));
                    }
                }
            }
            from = to;
        }
    }
    Ok(())
}

impl Document {
    /// Resolves inclusive video frame indices to a PCM sample range for WAV export.
    pub fn video_audio_range(
        &self,
        from: Option<u32>,
        to: Option<u32>,
    ) -> Result<VideoAudioRange, String> {
        let timeline = self.timeline.ok_or("document has no timeline")?;
        let sample_rate = self
            .audio
            .as_ref()
            .ok_or("document has no audio session")?
            .sample_rate;
        let from = from.unwrap_or(0);
        let to = to.unwrap_or(timeline.frames - 1);
        timeline.require_frame(from)?;
        timeline.require_frame(to)?;
        if from > to {
            return Err("video audio range must start at or before its last frame".into());
        }
        let boundary = |frame| frame_sample(i64::from(frame), sample_rate, timeline.fps).floor();
        let end = boundary(to + 1);
        if end > f64::from(AUDIO_MAX_END) {
            return Err(format!(
                "video audio range exceeds the WAV limit of {AUDIO_MAX_END} samples"
            ));
        }
        Ok(VideoAudioRange {
            from,
            to,
            start: boundary(from) as u32,
            end: end as u32,
            sample_rate,
        })
    }

    pub(super) fn require_timeline(&self) -> Result<Timeline, String> {
        self.timeline
            .ok_or_else(|| "document has no timeline".into())
    }

    pub(super) fn set_timeline(&mut self, timeline: Timeline) -> Result<(), String> {
        if self.has_pattern_arrangements() {
            return Err(
                "A project with saved pattern arrangements cannot acquire a Video timeline".into(),
            );
        }
        timeline.validate()?;
        self.validate_markers_in(timeline.frames)?;
        if self
            .timeline
            .is_some_and(|previous| previous.fps != timeline.fps)
            && self.has_audio_links()
        {
            return Err(
                "cannot change timeline frame rate while audio is linked to picture".into(),
            );
        }
        for layer in &self.layers {
            if let Some(span) = layer.span {
                span.validate(timeline).map_err(|error| {
                    format!(
                        "timeline would exclude span on layer {:?}: {error}",
                        layer.id
                    )
                })?;
            }
            layer.validate_title_keys(timeline)?;
            if let Some(last) = layer.keyframes.last()
                && last.frame >= timeline.frames
            {
                return Err(format!(
                    "timeline would exclude keyframe {} on layer {:?}",
                    last.frame, layer.id
                ));
            }
        }
        for group in &self.groups {
            if let Some(last) = group.keyframes.last()
                && last.frame >= timeline.frames
            {
                return Err(format!(
                    "timeline would exclude keyframe {} on group {:?}",
                    last.frame, group.id
                ));
            }
        }
        self.timeline = Some(timeline);
        self.conform_footage(timeline.fps);
        Ok(())
    }

    pub(super) fn clear_span(&mut self, id: &str) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let timeline = self.require_timeline()?;
        let layer = &self.layers[index];
        let composition = layer
            .instance
            .as_ref()
            .filter(|instance| instance.source_origin.is_some())
            .map(|instance| self.composition_bounds(instance))
            .transpose()?;
        if layer.has_title_keys() {
            return Err("remove title text keys before clearing the title span".into());
        }
        let source_bounds = layer_clock(layer)
            .map(SourceClock::bounds)
            .transpose()?
            .or(composition);
        let span = if let Some((start, end)) = source_bounds {
            let clip = |frame: i64| frame.clamp(0, i64::from(timeline.frames)) as u32;
            let span = LayerSpan {
                start: clip(start),
                end: clip(end),
            };
            span.validate(timeline)?;
            Some(span)
        } else {
            None
        };
        let edit = self.plan_linked_audio(index, span, None)?;
        self.layers[index].span = span;
        if span.is_none() {
            self.layers[index].editorial_label = None;
        }
        self.apply_linked_audio(edit);
        Ok(())
    }

    pub(super) fn split_layer(
        &mut self,
        id: &str,
        new_id: String,
        frame: u32,
    ) -> Result<(), String> {
        self.require_root_layer(id, "split")?;
        let index = self.unlocked_index(id)?;
        let timeline = self.require_timeline()?;
        let span = effective_span(&self.layers[index], timeline);
        if frame <= span.start || frame >= span.end {
            return Err(format!(
                "split frame must be strictly inside layer span {}..{}",
                span.start, span.end
            ));
        }
        let mut right = self.layers[index].clone();
        right.span = Some(LayerSpan {
            start: frame,
            end: span.end,
        });
        right.id = new_id.clone();
        self.append(right)?;
        self.copy_linked_level_state(id, &new_id);
        self.copy_motion_controller_link(id, &new_id);
        self.split_linked_audio(index, frame, &new_id)?;
        self.layers[index].span = Some(LayerSpan {
            start: span.start,
            end: frame,
        });
        self.layers[index + 1..].rotate_right(1);
        self.inherit_saved_track(saved_tracks::TrackKind::Video, id, &new_id);
        self.selection = Some(new_id);
        Ok(())
    }

    pub(super) fn set_keep_area(&mut self, id: &str, enabled: bool) -> Result<(), String> {
        self.require_timeline()?;
        let index = self.unlocked_index(id)?;
        self.layers[index].keep_area = enabled;
        Ok(())
    }

    pub(super) fn set_key(&mut self, id: &str, key: Keyframe) -> Result<(), String> {
        self.require_timeline()?.require_frame(key.frame)?;
        if key.is_empty()
            && KeyProperty::ALL
                .into_iter()
                .chain([KeyProperty::Shape])
                .all(|property| property.easing(&key).is_none())
        {
            return Err(
                "a keyframe edit must set at least one supported property or easing".into(),
            );
        }
        if let Some(index) = self.unlocked_group(id)? {
            let keys = &mut self.groups[index].keyframes;
            return put_keyframe(keys, key, Keyframe::validate_on_group);
        }
        let index = self.unlocked_index(id)?;
        let layer = &mut self.layers[index];
        if key.shape.is_some() {
            shape::protect_hinted_endpoints(&layer.keyframes, key.frame, key.shape.as_ref())?;
        }
        let mut keys = std::mem::take(&mut layer.keyframes);
        let result = put_keyframe(&mut keys, key, |key| key.validate(layer));
        layer.keyframes = keys;
        layer.shape_cache.clear();
        result
    }

    /// Finds an editable group. `None` means that the ID is not a group.
    pub(crate) fn unlocked_group(&self, id: &str) -> Result<Option<usize>, String> {
        let id = self.resolve_selection(id)?;
        let Some(index) = self.groups.iter().position(|group| group.id == id) else {
            return Ok(None);
        };
        crate::groups::Hierarchy::new(self)?.unlocked(self, id)?;
        Ok(Some(index))
    }

    /// Whether a group has keys of its own, which static exchange formats cannot keep.
    pub(crate) fn has_group_keys(&self) -> bool {
        self.groups.iter().any(|group| !group.keyframes.is_empty())
    }

    pub(super) fn remove_key(
        &mut self,
        id: &str,
        frame: u32,
        property: Option<KeyProperty>,
    ) -> Result<(), String> {
        self.require_timeline()?.require_frame(frame)?;
        let keys = if let Some(index) = self.unlocked_group(id)? {
            &mut self.groups[index].keyframes
        } else {
            let index = self.unlocked_index(id)?;
            let layer = &mut self.layers[index];
            layer.shape_cache.clear();
            &mut layer.keyframes
        };
        let index = keys
            .binary_search_by_key(&frame, |key| key.frame)
            .map_err(|_| format!("layer {id:?} has no keyframe at {frame}"))?;
        if keys[index].shape.is_some() && matches!(property, None | Some(KeyProperty::Shape)) {
            shape::protect_hinted_endpoints(keys, frame, None)?;
        }
        if let Some(property) = property {
            keys[index].remove(property)?;
            if !keys[index].is_empty() {
                return Ok(());
            }
        }
        keys.remove(index);
        Ok(())
    }

    pub(super) fn validate_timeline(&self) -> Result<(), String> {
        if let Some(timeline) = self.timeline {
            timeline.validate()?;
            self.validate_markers_in(timeline.frames)?;
        } else if !self.timeline_markers.is_empty() {
            return Err("Timeline markers require a timeline".into());
        }
        let (mut shape_keys, mut contour_cost) = (0, 0);
        for layer in self.layers.iter().filter(|layer| {
            layer.span.is_some()
                || !layer.keyframes.is_empty()
                || layer.has_title_keys()
                || layer_clock(layer).is_some()
        }) {
            let timeline = self.require_timeline()?;
            layer.validate_title_keys(timeline)?;
            // A composition instance shows one evaluated picture without a span.
            let evaluated = layer.span.is_none()
                && layer
                    .raster
                    .as_ref()
                    .is_some_and(|raster| raster.sampled_frame.is_some());
            if let Some(clock) = layer_clock(layer).filter(|_| !evaluated) {
                let span = layer.span.ok_or_else(|| {
                    format!(
                        "timed picture layer {:?} requires an explicit span",
                        layer.id
                    )
                })?;
                clock
                    .contains(span)
                    .map_err(|error| format!("span on layer {:?}: {error}", layer.id))?;
            }
            if let Some(span) = layer.span {
                span.validate(timeline)
                    .map_err(|error| format!("span on layer {:?}: {error}", layer.id))?;
            }
            let mut previous = None;
            for key in &layer.keyframes {
                if previous.is_some_and(|previous| previous >= key.frame) {
                    return Err(format!(
                        "keyframes on layer {:?} must have strictly increasing frames",
                        layer.id
                    ));
                }
                timeline.require_frame(key.frame)?;
                key.validate(layer).map_err(|error| {
                    format!("keyframe {} on layer {:?}: {error}", key.frame, layer.id)
                })?;
                if let Some(shape) = &key.shape {
                    shape_keys += 1;
                    contour_cost += shape.cost();
                    if shape_keys > shape::MAX_SHAPE_KEYS
                        || contour_cost > shape::MAX_SHAPE_SEGMENTS
                    {
                        return Err("document exceeds the total shape tween geometry budget".into());
                    }
                }
                previous = Some(key.frame);
            }
            validate_progress_segments(
                &layer.id,
                &layer.keyframes,
                [layer.width, layer.height],
                matches!(layer.kind, Shape::Raster),
            )?;
        }
        for group in &self.groups {
            let mut previous = None;
            for key in &group.keyframes {
                if previous.is_some_and(|previous| previous >= key.frame) {
                    return Err(format!(
                        "keyframes on group {:?} must have strictly increasing frames",
                        group.id
                    ));
                }
                self.require_timeline()?.require_frame(key.frame)?;
                key.validate_on_group().map_err(|error| {
                    format!("keyframe {} on group {:?}: {error}", key.frame, group.id)
                })?;
                previous = Some(key.frame);
            }
            validate_progress_segments(&group.id, &group.keyframes, [0.0, 0.0], false)?;
        }
        if let Some(timeline) = self.timeline {
            motion_path::validate(&self.layers, timeline)?;
        }
        shape::validate_hints(&self.layers)?;
        self.validate_sculpt_animation()?;
        self.validate_audio_links()
    }

    /// Evaluates the zero-based frame of an explicit timeline.
    ///
    /// Each keyed channel interpolates independently and holds its endpoint
    /// values. The returned document keeps the timeline and keyframes.
    pub fn at_frame(&self, frame: u32) -> Result<Self, String> {
        self.evaluate_frame(frame, false)
            .map(|(document, _)| document)
    }

    /// Returns the evaluated inspection state with sampled motion channels beside their layer.
    pub fn sample_frame(&self, frame: u32) -> Result<Value, String> {
        let (evaluated, motions) = self.evaluate_frame(frame, true)?;
        let mut state = evaluated.inspect();
        for (index, motion) in motions {
            state["layers"][index]["motion"] = serde_json::to_value(motion)
                .expect("validated motion values are JSON serializable");
        }
        for (id, local) in evaluated.sampled_symbol_frames(frame)? {
            if let Some(layer) = state["layers"]
                .as_array_mut()
                .and_then(|layers| layers.iter_mut().find(|layer| layer["id"] == id))
            {
                layer["symbol_frame"] = serde_json::json!(local);
            }
        }
        Ok(state)
    }

    fn evaluate_frame(
        &self,
        frame: u32,
        report_motion: bool,
    ) -> Result<(Self, Vec<(usize, Motion)>), String> {
        let timeline = self.require_timeline()?;
        timeline.require_frame(frame)?;
        for layer in &self.layers {
            layer.prepare_shape_keys()?;
        }
        let clips = self
            .groups
            .iter()
            .filter_map(|group| group.clip.as_deref())
            .collect::<HashSet<_>>();
        let mut evaluated = self.clone();
        evaluated.symbol_frame = Some(frame);
        evaluated.expression_blur.clear();
        let disabled: HashSet<_> = self
            .tracks
            .iter()
            .flat_map(|tracks| tracks.disabled_picture_ids())
            .collect();
        let mut absent = HashSet::new();
        let mut motions = Vec::new();
        for (index, layer) in evaluated.layers.iter_mut().enumerate() {
            if let Some(raster) = &mut layer.raster {
                raster.sampled_frame = None;
            }
            if disabled.contains(layer.id.as_str())
                || layer.span.is_some_and(|span| !span.contains(frame))
            {
                layer.visible = false;
                absent.insert(index);
                continue;
            }
            if let Some(clock) = layer_clock(layer) {
                let index = clock.index_at(frame).ok_or_else(|| {
                    format!("frame {frame} exceeds the source on layer {:?}", layer.id)
                })?;
                layer.raster.as_mut().expect("timed picture").sampled_frame = Some(index as usize);
            }
            layer.apply_title_hold(frame)?;
            let expression = self.expressions.get(&layer.id);
            if layer.keyframes.is_empty() && expression.is_none() {
                continue;
            }
            let clip_only = layer.fill == "none" && clips.contains(layer.id.as_str());
            layer.apply_shape_key(frame)?;
            if clip_only && layer.fill != "none" {
                layer.fill = "none".into();
            }
            let sample = layer.animation_sample(frame);
            layer.x = sample.x;
            layer.y = sample.y;
            layer.opacity = sample.opacity;
            if let Some(expression) = expression
                && let Some(blur) = expression.evaluate(
                    self,
                    &layer.id,
                    [&mut layer.x, &mut layer.y, &mut layer.opacity],
                    frame,
                    timeline.fps,
                )?
            {
                evaluated.expression_blur.insert(layer.id.clone(), blur);
            }
            if let Some(motion) = sample.motion {
                if motion.collapsed() {
                    layer.visible = false;
                    absent.insert(index);
                } else {
                    motion
                        .apply(layer)
                        .map_err(|error| format!("frame {frame} layer {:?}: {error}", layer.id))?;
                }
                if report_motion {
                    motions.push((index, motion));
                }
            }
        }
        for index in 0..evaluated.groups.len() {
            self.evaluate_group(&mut evaluated, index, frame, timeline.fps)?;
        }
        self.carry_content(&mut evaluated)?;
        if !absent.is_empty() {
            let absent: HashSet<_> = absent
                .into_iter()
                .map(|index| evaluated.layers[index].id.as_str())
                .collect();
            for group in &mut evaluated.groups {
                if group.clip.as_deref().is_some_and(|id| absent.contains(id)) {
                    group.visible = false;
                }
            }
        }
        evaluated.evaluate_motion_controllers(frame)?;
        evaluated.evaluate_multicam(frame)?;
        evaluated.evaluate_motion(frame);
        evaluated.apply_sculpt_physics_frame(frame)?;
        evaluated.apply_sculpt_animation_frame(frame)?;
        // Evaluation adjusts only presentation and cannot change track assignments or timing.
        evaluated.validate_document(false)?;
        Ok((evaluated, motions))
    }
}

impl Document {
    /// Places one group for a frame. Its keys work in the coordinates of its members, on top of
    /// the saved transform: x and y are offsets from the saved place, 0 without a key.
    fn evaluate_group(
        &self,
        evaluated: &mut Self,
        index: usize,
        frame: u32,
        fps: f64,
    ) -> Result<(), String> {
        let saved = &self.groups[index];
        let expression = self.expressions.get(&saved.id);
        if saved.keyframes.is_empty() && expression.is_none() {
            return Ok(());
        }
        let split = saved.keyframes.partition_point(|key| key.frame <= frame);
        let (before, after) = saved.keyframes.split_at(split);
        let value = |property| sample(before, after, frame, property, false);
        let mut x = value(KeyProperty::X).unwrap_or(0.0);
        let mut y = value(KeyProperty::Y).unwrap_or(0.0);
        let mut opacity = value(KeyProperty::Opacity).unwrap_or(saved.opacity);
        if let Some(expression) = expression
            && let Some(blur) =
                expression.evaluate(self, &saved.id, [&mut x, &mut y, &mut opacity], frame, fps)?
        {
            evaluated.expression_blur.insert(saved.id.clone(), blur);
        }
        let group = &mut evaluated.groups[index];
        group.opacity = opacity;
        let motion = if KeyProperty::MOTION.map(value).iter().any(Option::is_some) {
            // Without an anchor key the group turns and scales about the centre of its saved art.
            let centre = |low: f64, high: f64| low + (high - low) * 0.5;
            let anchor =
                if value(KeyProperty::AnchorX).is_some() && value(KeyProperty::AnchorY).is_some() {
                    [0.0; 2]
                } else {
                    let extent = self.group_content_extent(index)?;
                    [
                        centre(extent.min[0], extent.max[0]),
                        centre(extent.min[1], extent.max[1]),
                    ]
                };
            Motion::sampled(value, anchor[0] * 2.0, anchor[1] * 2.0)
        } else {
            None
        };
        if motion.is_some_and(Motion::collapsed) {
            group.visible = false;
            return Ok(());
        }
        let place = Matrix([1.0, 0.0, 0.0, 1.0, x, y]);
        let fail = |error| format!("frame {frame} group {:?}: {error}", saved.id);
        let local = match motion {
            Some(motion) => match motion.matrix(0.0, 0.0).map_err(fail)? {
                Some(turned) => place.compose(turned).map_err(fail)?,
                None => place,
            },
            None => place,
        };
        group.transform = group.transform.compose(local).map_err(fail)?;
        Ok(())
    }
}

/// Merges a key into an ordered list, or inserts it. The list stays as it was if the key is bad.
fn put_keyframe(
    keys: &mut Vec<Keyframe>,
    mut key: Keyframe,
    validate: impl Fn(&Keyframe) -> Result<(), String>,
) -> Result<(), String> {
    match keys.binary_search_by_key(&key.frame, |key| key.frame) {
        Ok(index) => {
            let mut merged = keys[index].clone();
            merged.merge(key);
            validate(&merged)?;
            merged.clear_linear_easing();
            keys[index] = merged;
        }
        Err(index) => {
            validate(&key)?;
            key.clear_linear_easing();
            keys.insert(index, key);
        }
    }
    Ok(())
}

pub(crate) fn frame_sample(frame: i64, sample_rate: u32, fps: f64) -> f64 {
    let value = legacy_frame_sample(frame, sample_rate, fps);
    let nearest = value.round();
    if (value - nearest).abs() <= 2.0 * f64::EPSILON * value.abs() {
        nearest
    } else {
        value
    }
}

pub(crate) fn legacy_frame_sample(frame: i64, sample_rate: u32, fps: f64) -> f64 {
    (frame as f64) * f64::from(sample_rate) / fps
}

fn layer_sequence(layer: &Layer) -> Option<&crate::raster::Sequence> {
    layer.raster.as_ref()?.sequence.as_ref()
}

/// Where the source of a timed picture lies on the timeline, also outside the layer's span.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SourceClock {
    pub(crate) start: i64,
    pub(crate) frames: i64,
}

impl SourceClock {
    pub(crate) fn bounds(self) -> Result<(i64, i64), String> {
        let end = self
            .start
            .checked_add(self.frames)
            .ok_or("source range overflows")?;
        Ok((self.start, end))
    }

    pub(crate) fn contains(self, span: LayerSpan) -> Result<(), String> {
        let (start, end) = self.bounds()?;
        if i64::from(span.start) < start || i64::from(span.end) > end {
            return Err(format!(
                "layer span exceeds its source, which has pictures for frames {} to {}",
                start.max(0),
                end - 1
            ));
        }
        Ok(())
    }

    pub(crate) fn index_at(self, frame: u32) -> Option<u32> {
        let index = i64::from(frame).checked_sub(self.start)?;
        (0..self.frames)
            .contains(&index)
            .then(|| u32::try_from(index).ok())?
    }
}

/// The clock of an image sequence or of linked footage.
pub(crate) fn layer_clock(layer: &Layer) -> Option<SourceClock> {
    if let Some(footage) = crate::raster::layer_footage(layer) {
        return Some(footage.clock());
    }
    let sequence = layer_sequence(layer)?;
    Some(SourceClock {
        start: sequence.start,
        frames: sequence.frames.len() as i64,
    })
}

/// The start of the source clock, for edits that move a clip.
pub(crate) fn layer_clock_start(layer: &mut Layer) -> Option<&mut i64> {
    let raster = layer.raster.as_mut()?;
    match (&mut raster.sequence, &mut raster.footage) {
        (Some(sequence), _) => Some(&mut sequence.start),
        (None, Some(footage)) => Some(&mut footage.start),
        (None, None) => None,
    }
}

/// The largest sum of values whose spans share a frame. A missing span covers every frame.
/// Shots that follow each other on a timeline do not add up.
pub(crate) fn busiest_frame(rows: impl IntoIterator<Item = (Option<LayerSpan>, u64)>) -> u64 {
    let mut always = 0_u64;
    let mut edges = Vec::new();
    for (span, value) in rows {
        match span {
            None => always = always.saturating_add(value),
            Some(span) => {
                // An end sorts before a start at the same frame.
                edges.push((span.start, true, value));
                edges.push((span.end, false, value));
            }
        }
    }
    edges.sort_unstable_by_key(|&(frame, opens, _)| (frame, opens));
    let (mut current, mut most) = (0_u64, 0_u64);
    for (_, opens, value) in edges {
        if opens {
            current = current.saturating_add(value);
            most = most.max(current);
        } else {
            current = current.saturating_sub(value);
        }
    }
    always.saturating_add(most)
}

fn effective_span(layer: &Layer, timeline: Timeline) -> LayerSpan {
    layer.span.unwrap_or(LayerSpan {
        start: 0,
        end: timeline.frames,
    })
}

pub(crate) struct AnimationSample {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) opacity: f64,
    pub(crate) motion: Option<Motion>,
}

impl Layer {
    pub(crate) fn animation_sample(&self, frame: u32) -> AnimationSample {
        let split = self.keyframes.partition_point(|key| key.frame <= frame);
        let (before, after) = self.keyframes.split_at(split);
        let value = |property: KeyProperty| sample(before, after, frame, property, self.keep_area);
        let opacity = value(KeyProperty::Opacity).unwrap_or(self.opacity);
        let mut motion = Motion::sampled(value, self.width, self.height);
        if self.keep_area
            && let Some(motion) = &mut motion
        {
            keep_area::compensate(motion, &self.keyframes);
        }
        if let Some([pivot_x, pivot_y, turn]) = Self::motion_path_sample(before, frame) {
            let mut motion = motion.unwrap_or(Motion {
                rotation: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                anchor_x: self.width * 0.5,
                anchor_y: self.height * 0.5,
            });
            motion.rotation += turn;
            return AnimationSample {
                x: pivot_x - motion.anchor_x,
                y: pivot_y - motion.anchor_y,
                opacity,
                motion: Some(motion),
            };
        }
        AnimationSample {
            x: value(KeyProperty::X).unwrap_or(self.x),
            y: value(KeyProperty::Y).unwrap_or(self.y),
            opacity,
            motion,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Motion {
    pub(crate) rotation: f64,
    pub(crate) scale_x: f64,
    pub(crate) scale_y: f64,
    pub(crate) anchor_x: f64,
    pub(crate) anchor_y: f64,
}

impl Motion {
    fn sampled(
        value: impl Fn(KeyProperty) -> Option<f64>,
        width: f64,
        height: f64,
    ) -> Option<Self> {
        let channels = KeyProperty::MOTION.map(value);
        if channels.iter().all(Option::is_none) {
            return None;
        }
        let [rotation, scale_x, scale_y, anchor_x, anchor_y] = channels;
        Some(Self {
            rotation: rotation.unwrap_or(0.0),
            scale_x: scale_x.unwrap_or(1.0),
            scale_y: scale_y.unwrap_or(1.0),
            anchor_x: anchor_x.unwrap_or(width * 0.5),
            anchor_y: anchor_y.unwrap_or(height * 0.5),
        })
    }

    pub(crate) fn collapsed(self) -> bool {
        self.scale_x == 0.0 || self.scale_y == 0.0
    }

    fn apply(self, layer: &mut Layer) -> Result<(), String> {
        let Some(local) = self.matrix(layer.x, layer.y)? else {
            return Ok(());
        };
        let transform = layer.transform.unwrap_or(Matrix::IDENTITY).compose(local)?;
        layer.transform = (transform != Matrix::IDENTITY).then_some(transform);
        Ok(())
    }

    /// The turn and scale about the anchor of art whose corner is at `x`, `y`. `None` changes nothing.
    fn matrix(self, x: f64, y: f64) -> Result<Option<Matrix>, String> {
        // Keep unwrapped channel values in state. Reduce only for trigonometry.
        let (sin, cos) = match self.rotation % 360.0 {
            0.0 => (0.0, 1.0),
            90.0 | -270.0 => (1.0, 0.0),
            180.0 | -180.0 => (0.0, -1.0),
            270.0 | -90.0 => (-1.0, 0.0),
            angle => angle.to_radians().sin_cos(),
        };
        if sin == 0.0 && cos == 1.0 && self.scale_x == 1.0 && self.scale_y == 1.0 {
            return Ok(None);
        }
        let (x, y) = (x + self.anchor_x, y + self.anchor_y);
        if !x.is_finite() || !y.is_finite() {
            return Err("sampled motion anchor exceeds the layer coordinate range".into());
        }
        let (a, b, c, d) = (
            self.scale_x * cos,
            self.scale_x * sin,
            -self.scale_y * sin,
            self.scale_y * cos,
        );
        Ok(Some(Matrix([
            a,
            b,
            c,
            d,
            (1.0 - a).mul_add(x, -c * y),
            (1.0 - d).mul_add(y, -b * x),
        ])))
    }
}

fn sample(
    before: &[Keyframe],
    after: &[Keyframe],
    frame: u32,
    property: KeyProperty,
    keep_area: bool,
) -> Option<f64> {
    let previous = before.iter().rev().find_map(|key| {
        property
            .get(key)
            .map(|value| (key.frame, value, property.easing(key)))
    });
    if let Some((last, value, _)) = previous
        && last == frame
    {
        return Some(value);
    }
    let next = after
        .iter()
        .find_map(|key| property.get(key).map(|value| (key.frame, value)));
    match (previous, next) {
        (Some((from, a, curve)), Some((to, b))) => {
            if a == b || curve.is_some_and(TimingCurve::is_hold) {
                return Some(a);
            }
            let t = f64::from(frame - from) / f64::from(to - from);
            if let Some(TimingCurve::Points(points)) = curve
                && matches!(property, KeyProperty::X | KeyProperty::Y)
            {
                return Some(interpolate_position(a, b, points.at(t)));
            }
            let eased = curve.and_then(|curve| curve.eased(t));
            let t = eased.unwrap_or(t);
            if keep_area
                && matches!(property, KeyProperty::ScaleX | KeyProperty::ScaleY)
                && a != 0.0
                && b != 0.0
                && a.is_sign_negative() == b.is_sign_negative()
            {
                // Outside 0 to 1 this approaches zero and never passes it.
                return Some(keep_area::geometric(a, b, t));
            }
            // Opposite-signed values may have a nonrepresentable difference.
            let value = if a.is_sign_negative() == b.is_sign_negative() {
                (b - a).mul_add(t, a)
            } else if eased.is_some() {
                a.mul_add(1.0 - t, b * t)
            } else {
                // Integer distance weights preserve exact zero crossings such as 1 → -2.
                let left = a * f64::from(to - frame);
                let right = b * f64::from(frame - from);
                if left.is_finite() && right.is_finite() {
                    (left + right) / f64::from(to - from)
                } else {
                    a.mul_add(1.0 - t, b * t)
                }
            };
            if !curve.is_some_and(TimingCurve::overshoots) {
                return Some(value.clamp(a.min(b), a.max(b)));
            }
            Some(match property {
                KeyProperty::Opacity => value.clamp(0.0, 1.0),
                // A picture that shrinks to nothing stays at nothing. It does not turn inside out.
                KeyProperty::ScaleX | KeyProperty::ScaleY if a >= 0.0 && b >= 0.0 => value.max(0.0),
                KeyProperty::ScaleX | KeyProperty::ScaleY if a <= 0.0 && b <= 0.0 => value.min(0.0),
                _ => value,
            })
        }
        (Some((_, value, _)), None) | (None, Some((_, value))) => Some(value),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::Pixmap;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn shots_in_a_row_do_not_add_up_but_overlaps_do() {
        let span = |start, end| Some(LayerSpan { start, end });
        assert_eq!(busiest_frame([(span(0, 5), 7), (span(5, 9), 6)]), 7);
        assert_eq!(busiest_frame([(span(0, 6), 7), (span(5, 9), 6)]), 13);
        assert_eq!(busiest_frame([(None, 2), (span(3, 4), 1)]), 3);
        assert_eq!(busiest_frame([]), 0);
    }

    #[test]
    fn video_audio_uses_adjacent_half_open_boundaries_and_stored_fps() {
        for (rate, fps, boundaries) in [
            (44_100, 12.0, [3675, 7350, 11025, 14700]),
            (44_100, 23.976, [1839, 3678, 5518, 7357]),
            (44_100, 29.97, [1471, 2942, 4414, 5885]),
            (44_100, 30.0, [1470, 2940, 4410, 5880]),
            (48_000, 12.0, [4000, 8000, 12000, 16000]),
            (48_000, 23.976, [2002, 4004, 6006, 8008]),
            (48_000, 29.97, [1601, 3203, 4804, 6406]),
            (48_000, 30.0, [1600, 3200, 4800, 6400]),
        ] {
            let wav = crate::audio::tests::tone(2, rate, 80);
            let mut doc = Document::from_wav(&wav, "tone").unwrap();
            doc.edit(&[json!({"op":"set_timeline","fps":fps,"frames":4})])
                .unwrap();
            let mut start = 0;
            for (i, end) in boundaries.into_iter().enumerate() {
                let frame = i as u32;
                assert_eq!(
                    doc.video_audio_range(Some(frame), Some(frame)).unwrap(),
                    VideoAudioRange {
                        from: frame,
                        to: frame,
                        start,
                        end,
                        sample_rate: rate
                    }
                );
                start = end;
            }
            let full = doc.video_audio_range(None, None).unwrap();
            assert_eq!(
                (full.from, full.to, full.start, full.end),
                (0, 3, 0, boundaries[3])
            );
        }
    }

    #[test]
    fn video_audio_requires_session_and_timeline_and_checks_bounds() {
        let mut visual = document();
        visual.edit(&[timeline()]).unwrap();
        assert!(
            visual
                .video_audio_range(None, None)
                .unwrap_err()
                .contains("no audio")
        );
        let wav = crate::audio::tests::tone(1, 48_000, 80);
        let mut doc = Document::from_wav(&wav, "tone").unwrap();
        assert!(
            doc.video_audio_range(None, None)
                .unwrap_err()
                .contains("no timeline")
        );
        doc.edit(&[json!({"op":"set_timeline","fps":1,"frames":1_000_000})])
            .unwrap();
        for (from, to) in [
            (Some(3), Some(2)),
            (None, Some(1_000_000)),
            (Some(u32::MAX), None),
            (None, None),
            (Some(1_800), Some(1_800)),
        ] {
            assert!(doc.video_audio_range(from, to).is_err());
        }
        let last = doc.video_audio_range(Some(1_799), Some(1_799)).unwrap();
        assert_eq!(last.end, 86_400_000);
        doc.edit(&[json!({"op":"remove_clip","id":"tone"})])
            .unwrap();
        let wav = doc.bounce_wav(Some(last.start), Some(last.end)).unwrap();
        assert_eq!(wav.len(), 44 + 4 * 48_000);
        assert!(wav[44..].iter().all(|&byte| byte == 0));
    }

    fn rectangle(id: &str) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":2,"y":4,"width":16,"height":12,"fill":"#ff6535"})
    }

    fn document() -> Document {
        let mut doc = Document::new(144, 96).unwrap();
        doc.edit(&[rectangle("badge")]).unwrap();
        doc
    }

    fn timeline() -> Value {
        json!({"op":"set_timeline","fps":12,"frames":24})
    }

    #[test]
    fn matches_the_reference_sampled_motion_and_opacity_in_png() {
        let mut doc = document();
        let static_svg = doc.svg().unwrap();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25}),
            json!({"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1}),
        ])
        .unwrap();
        let source = doc.inspect();
        assert_eq!(doc.inspect()["timeline"], json!({"fps":12.0,"frames":24}));
        assert_eq!(doc.inspect()["layers"][0]["keyframes"][0]["frame"], 3);
        assert_eq!(doc.svg().unwrap(), static_svg);
        for (frame, x, y, opacity) in [
            (0, 8, 12, 1.0),
            (3, 8, 12, 1.0),
            (6, 32, 24, 0.8125),
            (9, 56, 36, 0.625),
            (12, 80, 48, 0.4375),
            (15, 104, 60, 0.25),
            (18, 104, 60, 0.25),
            (23, 104, 60, 0.25),
        ] {
            let sampled = doc.at_frame(frame).unwrap();
            let state = sampled.inspect();
            assert_eq!(state["layers"][0]["opacity"], opacity);
            assert_eq!(
                state["layers"][0]["keyframes"],
                source["layers"][0]["keyframes"]
            );
            assert_eq!(state["timeline"], source["timeline"]);
            let raster = Pixmap::decode_png(&sampled.render_png(None, 1, None).unwrap()).unwrap();
            assert_eq!((raster.width(), raster.height()), (144, 96));
            for py in 0..raster.height() {
                for px in 0..raster.width() {
                    let p = raster.pixel(px, py).unwrap();
                    if (x..x + 16).contains(&px) && (y..y + 12).contains(&py) {
                        for (actual, original) in [p.red(), p.green(), p.blue(), p.alpha()]
                            .into_iter()
                            .zip([255, 101, 53, 255])
                        {
                            let expected = (f64::from(original) * opacity).round() as u8;
                            assert!(
                                actual.abs_diff(expected) <= 1,
                                "frame {frame} pixel {px},{py}"
                            );
                        }
                    } else {
                        assert_eq!(p.alpha(), 0, "frame {frame} pixel {px},{py}");
                    }
                }
            }
        }
        assert!(doc.at_frame(24).is_err());
        assert_eq!(doc.inspect(), source);
    }

    #[test]
    fn channels_interpolate_independently_and_keys_merge_or_remove_by_property() {
        let mut doc = document();
        doc.edit(&[timeline(), json!({"op":"select","id":"badge"})])
            .unwrap();
        doc.edit(&[
            json!({"op":"set_key","id":"@selection","frame":3,"x":10}),
            json!({"op":"set_key","id":"@selection","frame":9,"opacity":0.25}),
            json!({"op":"set_key","id":"@selection","frame":15,"x":22}),
            json!({"op":"set_key","id":"@selection","frame":3,"y":40}),
            json!({"op":"set_key","id":"@selection","frame":3,"x":12}),
            json!({"op":"transform","id":"badge","matrix":[0,1,-1,0,80,4]}),
        ])
        .unwrap();
        let frame = doc.at_frame(9).unwrap();
        let state = frame.inspect();
        assert_eq!(state["layers"][0]["x"], 17.0);
        assert_eq!(state["layers"][0]["y"], 40.0);
        assert_eq!(state["layers"][0]["opacity"], 0.25);
        assert_eq!(frame.bounds("badge").unwrap().x, 28.0);
        assert_eq!(frame.bounds("badge").unwrap().y, 21.0);
        assert_eq!(state["layers"][0]["keyframes"].as_array().unwrap().len(), 3);
        assert_eq!(
            state["layers"][0]["keyframes"][0],
            json!({"frame":3,"x":12.0,"y":40.0})
        );
        doc.edit(&[
            json!({"op":"remove_key","id":"badge","frame":3,"property":"y"}),
            json!({"op":"remove_key","id":"badge","frame":9,"property":"opacity"}),
            json!({"op":"remove_key","id":"badge","frame":15}),
        ])
        .unwrap();
        let edited = doc.at_frame(22).unwrap().inspect();
        assert_eq!(
            edited["layers"][0]["keyframes"],
            json!([{"frame":3,"x":12.0}])
        );
        assert_eq!(edited["layers"][0]["x"], 12.0);
        assert_eq!(edited["layers"][0]["y"], 4.0);
        assert_eq!(edited["layers"][0]["opacity"], 1.0);
        doc.edit(&[json!({"op":"remove_key","id":"badge","frame":3})])
            .unwrap();
        assert!(doc.inspect()["layers"][0].get("keyframes").is_none());
    }

    #[test]
    fn locks_selection_and_animated_booleans_are_checked_atomically() {
        let mut doc = document();
        let source = doc.inspect();
        assert!(doc.at_frame(0).unwrap_err().contains("no timeline"));
        assert!(
            doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,"x":2})])
                .is_err()
        );
        assert_eq!(doc.inspect(), source);
        doc.edit(&[
            timeline(),
            rectangle("other"),
            json!({"op":"select","id":"badge"}),
            json!({"op":"set_key","id":"badge","frame":20,"x":6}),
        ])
        .unwrap();
        let source = doc.inspect();
        for invalid in [
            json!({"op":"set_timeline","fps":12,"frames":20}),
            json!({"op":"set_timeline","fps":0,"frames":24}),
            json!({"op":"set_timeline","fps":241,"frames":24}),
            json!({"op":"set_timeline","fps":24,"frames":0}),
            json!({"op":"set_timeline","fps":24,"frames":1_000_001}),
            json!({"op":"set_key","id":"badge","frame":24,"x":6}),
            json!({"op":"set_key","id":"badge","frame":2,"opacity":-0.1}),
            json!({"op":"set_key","id":"badge","frame":2,"opacity":1.1}),
            json!({"op":"set_key","id":"badge","frame":2,"width":12}),
            json!({"op":"set_key","id":"badge","frame":2}),
            json!({"op":"set_key","id":"badge","frame":2,"x":null}),
            json!({"op":"remove_key","id":"badge","frame":20,"property":"y"}),
            json!({"op":"remove_key","id":"badge","frame":20,"property":"width"}),
            json!({"op":"remove_key","id":"badge","frame":20,"property":null}),
            json!({"op":"remove_key","id":"badge","frame":21}),
            json!({"op":"boolean","id":"combined","mode":"union","members":["badge","other"]}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"set_key","id":"@selection","frame":2,"x":8}),
                    invalid.clone(),
                ])
                .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), source);
        }
        doc.edit(&[
            json!({"op":"select","id":"other"}),
            json!({"op":"set_key","id":"@selection","frame":3,"y":8}),
            json!({"op":"duplicate","id":"badge","new_id":"copy"}),
            json!({"op":"set","id":"badge","locked":true}),
        ])
        .unwrap();
        let state = doc.inspect();
        assert_eq!(
            state["layers"][0]["keyframes"],
            state["layers"][2]["keyframes"]
        );
        assert!(state["layers"][1].get("keyframes").is_none());
        assert!(
            doc.edit(&[json!({"op":"set_key","id":"badge","frame":10,"x":2})])
                .unwrap_err()
                .contains("locked")
        );
        assert!(
            doc.edit(&[json!({"op":"remove_key","id":"badge","frame":3})])
                .unwrap_err()
                .contains("locked")
        );
        assert_eq!(doc.inspect(), state);
        doc.edit(&[
            json!({"op":"delete","id":"copy"}),
            json!({"op":"set","id":"badge","locked":false}),
            json!({"op":"remove_key","id":"badge","frame":20}),
            json!({"op":"set_timeline","fps":240,"frames":4}),
        ])
        .unwrap();
        assert_eq!(doc.at_frame(3).unwrap().inspect()["layers"][0]["y"], 8.0);
    }

    fn native_roundtrip(doc: &Document, inspected: &Value) -> (Value, Document) {
        let native = serde_json::to_value(doc).unwrap();
        assert!(native.get("timeline_clock").is_none());
        let reopened: Document = serde_json::from_value(native.clone()).unwrap();
        assert_eq!(serde_json::to_value(&reopened).unwrap(), native);
        assert_eq!(&reopened.inspect(), inspected);

        if let Some(clock) = doc.timeline_clock() {
            assert_eq!(inspected["timeline_clock"], json!(clock));
            let mut corrupt = native.clone();
            corrupt["timeline_clock"] = inspected["timeline_clock"].clone();
            assert!(serde_json::from_value::<Document>(corrupt).is_err());
        } else {
            assert!(inspected.get("timeline_clock").is_none());
        }
        (native, reopened)
    }

    #[test]
    fn rejects_corrupt_serialized_keys_without_changing_legacy_schema() {
        let mut doc = document();
        let old = doc.inspect();
        assert!(old.get("timeline").is_none());
        assert!(old["layers"][0].get("keyframes").is_none());
        native_roundtrip(&doc, &old);

        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":5,"y":8}),
        ])
        .unwrap();
        let inspected = doc.inspect();
        let (saved, reopened) = native_roundtrip(&doc, &inspected);
        for malformed in [
            json!(null),
            json!([{"frame":3,"x":2},{"frame":1,"y":1}]),
            json!([{"frame":3,"x":2},{"frame":3,"y":1}]),
            json!([{"frame":3}]),
            json!([{"frame":3,"x":null,"y":4}]),
            json!([{"frame":24,"x":2}]),
            json!([{"frame":-1,"x":2}]),
            json!([{"frame":0.5,"x":2}]),
            json!([{"frame":3,"opacity":2}]),
            json!([{"frame":3,"x":2,"width":8}]),
        ] {
            let mut corrupt = saved.clone();
            corrupt["layers"][0]["keyframes"] = malformed.clone();
            assert!(
                serde_json::from_value::<Document>(corrupt).is_err(),
                "{malformed}"
            );
        }
        for malformed in [
            json!({"fps":12,"frames":5}),
            json!({"fps":0,"frames":24}),
            json!({"fps":12,"frames":24,"id":"bad"}),
            json!(null),
        ] {
            let mut corrupt = saved.clone();
            corrupt["timeline"] = malformed.clone();
            assert!(
                serde_json::from_value::<Document>(corrupt).is_err(),
                "{malformed}"
            );
        }
        let mut untimed = saved.clone();
        untimed.as_object_mut().unwrap().remove("timeline");
        assert!(serde_json::from_value::<Document>(untimed).is_err());
        assert_eq!(
            reopened.at_frame(3).unwrap().inspect()["layers"][0]["y"],
            8.0
        );
    }

    #[test]
    fn fractional_fps_round_trips_through_the_saved_document() {
        let mut doc = document();
        doc.edit(&[json!({"op":"set_timeline","fps":29.97,"frames":60})])
            .unwrap();
        let saved = serde_json::to_string(&doc).unwrap();
        assert!(saved.contains("\"fps\":29.97"));
        let restored: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            restored.inspect()["timeline"],
            json!({"fps":29.97,"frames":60})
        );
        assert_eq!(restored.at_frame(59).unwrap().inspect(), doc.inspect());
        for fps in [0.99, 240.01, -1.25] {
            assert!(
                doc.edit(&[json!({"op":"set_timeline","fps":fps,"frames":60})])
                    .is_err()
            );
        }
    }

    #[test]
    fn interpolation_handles_opposite_extreme_coordinates() {
        let mut doc = document();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":0,"x":-1e308}),
            json!({"op":"set_key","id":"badge","frame":2,"x":1e308}),
        ])
        .unwrap();
        assert_eq!(doc.at_frame(1).unwrap().inspect()["layers"][0]["x"], 0.0);
    }

    #[test]
    fn outgoing_easing_matches_sampled_reference_positions() {
        for (curve, positions) in [
            (
                json!("ease-in"),
                [26.916079925513657, 50.84191940389838, 81.18650548902977],
            ),
            (
                json!("ease-out"),
                [46.81349451097021, 77.15808059610163, 101.08392007448634],
            ),
            (json!("ease-in-out"), [31.0, 64.0, 97.0]),
            (json!("hold"), [16.0, 16.0, 16.0]),
            (
                json!([0.7, 0, 0.85, 1]),
                [20.587619569169437, 37.08872461082512, 71.65329002274514],
            ),
        ] {
            let mut doc = document();
            doc.edit(&[
                timeline(),
                json!({"op":"set_key","id":"badge","frame":3,"x":8,"scale_x":1,"easing":{"x":curve}}),
                json!({"op":"set_key","id":"badge","frame":7,"y":20}),
                json!({"op":"set_key","id":"badge","frame":15,"x":104,"scale_x":-2}),
            ]).unwrap();
            for (frame, expected) in [6, 9, 12].into_iter().zip(positions) {
                let layer = &doc.sample_frame(frame).unwrap()["layers"][0];
                let x = layer["x"].as_f64().unwrap();
                assert!(
                    (x + 8.0 - expected).abs() < 1e-8,
                    "{curve}: frame {frame}: {x}"
                );
                assert_eq!(layer["y"], 20.0);
            }
            let layer = &doc.sample_frame(7).unwrap()["layers"][0];
            assert_eq!(layer["motion"]["scale_x"], 0.0);
            assert_eq!(layer["visible"], false);
            assert_eq!(doc.sample_frame(0).unwrap()["layers"][0]["x"], 8.0);
            assert_eq!(doc.sample_frame(15).unwrap()["layers"][0]["x"], 104.0);
        }
    }

    #[test]
    fn explicit_position_handles_shape_each_side_without_changing_the_knots() {
        let left = json!([[0.1666666716337204, 0.1666666716337204], [0.5, 1.25]]);
        let right = json!([[0.74, 1.42], [0.8333333730697632, 0.8333333730697632]]);
        let mut doc = document();
        let wire = json!({"points":[[0.5,1.25]],"handles":[left,right]});
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":0,"x":14,"y":13,"easing":{"x":wire}}),
            json!({"op":"set_key","id":"badge","frame":8,"x":88}),
        ])
        .unwrap();
        let inspected = doc.inspect();
        let (_, reopened) = native_roundtrip(&doc, &inspected);
        let values = |document: &Document| -> Vec<f64> {
            (0..=8)
                .map(|frame| {
                    document.sample_frame(frame).unwrap()["layers"][0]["x"]
                        .as_f64()
                        .unwrap()
                })
                .collect()
        };
        let initial = values(&reopened);
        let reference = [
            14.0, 29.787384, 52.278599, 78.142822, 106.5, 108.308235, 100.138084, 88.118515, 88.0,
        ];
        assert!(
            initial
                .iter()
                .zip(reference)
                .all(|(actual, expected)| (actual - expected).abs() < 1e-4)
        );
        let mut edited = wire.clone();
        edited["handles"][1][0] = json!([0.5, 1.25]);
        doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,"easing":{"x":edited}})])
            .unwrap();
        let after = values(&doc);
        assert_eq!(initial[..5], after[..5]);
        assert_eq!(initial[8], after[8]);
        assert!(initial[5] - after[5] > 11.5);
        assert_eq!(
            doc.inspect()["layers"][0]["keyframes"][0]["easing"]["x"]["handles"][0],
            left
        );
    }

    #[test]
    fn explicit_handles_validate_counts_time_extrema_and_coordinates() {
        let mut doc = document();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":0,"x":0}),
            json!({"op":"set_key","id":"badge","frame":8,"x":1.6e308}),
        ])
        .unwrap();
        let before = doc.inspect();
        for malformed in [
            json!({"points":[],"handles":[[[0.2,0],[0.7,1]]]}),
            json!({"points":[[0.5,0.5]],"handles":[]}),
            json!({"points":[[0.5,0.5]],"handles":null}),
            json!({"points":[[0.5,0.5]],"handles":[[[0.35,0.3],[0.25,0.5]],[[0.6,0.7],[0.8,0.9]]]}),
            json!({"points":[[0.5,0.5]],"handles":[[[0.2,0.3],[0.53,0.5]],[[0.6,0.7],[0.8,0.9]]]}),
            json!({"points":[[0.5,0.5]],"handles":[[[0.2,-1.01],[0.4,0.5]],[[0.6,0.7],[0.8,0.9]]]}),
            json!({"points":[[0.5,0.5]],"handles":[[[0.2,0.3],[0.4,0.5]],[[0.6,0.7],[0.8,2.01]]]}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"set_key","id":"badge","frame":0,"easing":{"x":malformed}})
                ])
                .is_err(),
                "{malformed}"
            );
            assert_eq!(doc.inspect(), before);
        }
        let curve: ProgressCurve = serde_json::from_value(json!({"points":[[0.5,1.25]],
            "handles":[[[0.,0.],[0.,0.]],[[1.,1.],[1.,1.]]]}))
        .unwrap();
        curve.validate().unwrap();
        for (time, expected) in [(0., 0.), (0.5, 1.25), (1., 1.)] {
            assert_eq!(curve.at(time), expected);
        }
        assert!(curve.at(0.75).is_finite());
    }

    #[test]
    fn position_curve_keeps_points_and_samples_the_measured_overshoot() {
        let mut doc = document();
        let curve = json!({"points":[[0.5,1.25]]});
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":0,"x":14,"y":13,"easing":{"x":curve,"y":"hold"}}),
            json!({"op":"set_key","id":"badge","frame":2,"opacity":0.5}),
            json!({"op":"set_key","id":"badge","frame":8,"x":88,"y":18}),
        ]).unwrap();
        let inspected = doc.inspect();
        let (_, reopened) = native_roundtrip(&doc, &inspected);
        for (frame, x, y) in [
            (0, 14.0, 13.0),
            (2, 60.25, 13.0),
            (4, 106.5, 13.0),
            (6, 97.25, 13.0),
            (8, 88.0, 18.0),
            (16, 88.0, 18.0),
        ] {
            let sampled = reopened.sample_frame(frame).unwrap();
            assert_eq!(sampled["layers"][0]["x"], x);
            assert_eq!(sampled["layers"][0]["y"], y);
        }
        assert_eq!(inspected["layers"][0]["keyframes"][0]["easing"]["x"], curve);
        doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,
            "easing":{"x":{"points":[[0.25,-0.25],[0.5,1.25],[0.75,1.02]]}}})])
            .unwrap();
        for (frame, x) in [(2, -4.5), (4, 106.5), (6, 89.48)] {
            let actual = doc.sample_frame(frame).unwrap()["layers"][0]["x"]
                .as_f64()
                .unwrap();
            assert!((actual - x).abs() < 1e-9);
        }
        doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,"easing":{"x":"linear"}})])
            .unwrap();
        assert_eq!(doc.sample_frame(4).unwrap()["layers"][0]["x"], 51.0);
    }

    #[test]
    fn position_curve_rejects_invalid_points_channels_and_endpoints_atomically() {
        let mut doc = document();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":0,"x":-1e308,"opacity":0.3}),
            json!({"op":"set_key","id":"badge","frame":2,"x":1e308,"opacity":1}),
        ])
        .unwrap();
        let initial = doc.inspect();
        for easing in [
            json!({"x":{"points":[[0.5,1.5]]}}),
            json!({"x":{"points":[[0.25,1],[0.25,0.8]]}}),
            json!({"x":{"points":[[0,0],[0.5,1]]}}),
            json!({"x":{"points":[[1,1]]}}),
            json!({"x":{"points":[[0.5,2.01]]}}),
            json!({"x":[0.2,2.01,0.3,1]}),
            json!({"x":[1.2,1,0.3,1]}),
            json!({"x":{"points":[]}}),
            json!({"x":{"points":[[0.1,0],[0.2,0],[0.3,0],[0.4,0],[0.5,0],[0.6,0],[0.7,0],[0.8,0],[0.9,0]]}}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_key","id":"badge","frame":0,"easing":easing})])
                    .is_err(),
                "{easing}"
            );
            assert_eq!(doc.inspect(), initial);
        }
        doc.edit(&[
            json!({"op":"set_key","id":"badge","frame":0,"x":0,"easing":{"x":{"points":[[0.5,1.5]]}}}),
            json!({"op":"set_key","id":"badge","frame":2,"x":20}),
        ]).unwrap();
        let safe = doc.inspect();
        assert!(
            doc.edit(&[json!({"op":"set_key","id":"badge","frame":2,"x":1.6e308})])
                .is_err()
        );
        assert_eq!(doc.inspect(), safe);
    }

    #[test]
    fn curves_overshoot_except_where_a_value_has_a_limit() {
        let at = |curve: &Value, property: &str, from: f64, to: f64, frame: u32| {
            let mut doc = document();
            doc.edit(&[
                timeline(),
                json!({"op":"set_key","id":"badge","frame":0,(property):from,"easing":{(property):curve}}),
                json!({"op":"set_key","id":"badge","frame":20,(property):to}),
            ])
            .unwrap();
            let layer = &doc.sample_frame(frame).unwrap()["layers"][0];
            match property {
                "x" | "opacity" => layer[property].as_f64().unwrap(),
                _ => layer["motion"][property].as_f64().unwrap(),
            }
        };
        let peak = |curve: Value, property: &str, from: f64, to: f64| {
            (0..=20)
                .map(|frame| at(&curve, property, from, to, frame))
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| {
                    [low.min(value), high.max(value)]
                })
        };
        for (curve, low, high) in [
            (json!("back-out"), 0.0, 110.0),
            (json!([0.34, 1.56, 0.64, 1]), 0.0, 110.0),
            (json!("back-in"), -10.0, 100.0),
            (json!("back-in-out"), -9.7, 109.7),
            (json!("bounce-out"), 0.0, 100.0),
            (json!("spring"), 0.0, 120.6),
        ] {
            let [bottom, top] = peak(curve.clone(), "x", 0.0, 100.0);
            assert!((bottom - low).abs() < 2.0, "{curve}: {bottom}");
            assert!((top - high).abs() < 2.0, "{curve}: {top}");
            for (frame, value) in [(0, 0.0), (20, 100.0)] {
                assert_eq!(at(&curve, "x", 0.0, 100.0, frame), value, "{curve}");
            }
        }
        assert!(peak(json!("back-out"), "scale_x", 0.0, 1.0)[1] > 1.08);
        assert!(peak(json!({"points":[[0.5,1.25]]}), "rotation", 0.0, 90.0)[1] > 110.0);
        // Opacity has a limit, and a scale to zero does not mirror the picture.
        assert_eq!(peak(json!("back-out"), "opacity", 0.0, 1.0), [0.0, 1.0]);
        assert_eq!(peak(json!("back-out"), "scale_x", 1.0, 0.0), [0.0, 1.0]);

        let mut doc = document();
        let error = doc
            .edit(&[
                timeline(),
                json!({"op":"set_key","id":"badge","frame":0,"shape":{"kind":"rectangle","width":4,"height":4,"fill":"#ffffff"},"easing":{"shape":"back-out"}}),
            ])
            .unwrap_err();
        assert!(
            error.contains("a shape tween cannot go past its keys"),
            "{error}"
        );
    }

    #[test]
    fn easing_edits_merge_remove_and_validate_atomically() {
        let mut doc = document();
        doc.edit(&[
            timeline(),
            json!({"op":"set_key","id":"badge","frame":3,"x":8,"y":9,"easing":{"x":"ease-in","y":"ease-out"}}),
            json!({"op":"set_key","id":"badge","frame":3,"x":10}),
            json!({"op":"set_key","id":"badge","frame":3,"easing":{"y":"hold"}}),
        ]).unwrap();
        let saved = doc.inspect();
        assert_eq!(
            saved["layers"][0]["keyframes"][0],
            json!({"frame":3,"x":10.0,"y":9.0,"easing":{"x":"ease-in","y":"hold"}})
        );
        let (native, _) = native_roundtrip(&doc, &saved);
        for (frame, easing) in [
            (3, json!({"x":"unknown"})),
            (3, json!({"x":[0,0,1.01,1]})),
            (3, json!({"x":[0,0,1]})),
            (3, json!({"x":null})),
            (3, json!(null)),
            (3, json!({"width":"hold"})),
            (3, json!({"rotation":"linear"})),
            (4, json!({"x":"hold"})),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"set_key","id":"badge","frame":3,"x":11}),
                    json!({"op":"set_key","id":"badge","frame":frame,"easing":easing}),
                ])
                .is_err(),
                "{easing}"
            );
            assert_eq!(doc.inspect(), saved);
        }
        let mut malformed = native;
        malformed["layers"][0]["keyframes"][0]["easing"]["scale_x"] = json!("hold");
        assert!(serde_json::from_value::<Document>(malformed).is_err());
        doc.edit(&[
            json!({"op":"remove_key","id":"badge","frame":3,"property":"y"}),
            json!({"op":"set_key","id":"badge","frame":3,"easing":{"x":"linear"}}),
        ])
        .unwrap();
        assert_eq!(
            doc.inspect()["layers"][0]["keyframes"][0],
            json!({"frame":3,"x":10.0})
        );
    }

    #[test]
    fn motion_uses_sampled_pivot_and_unwrapped_rotation_before_base_transform() {
        let mut doc = Document::new(48, 48).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"badge","kind":"rectangle","x":0,"y":0,"width":8,"height":6}),
            json!({"op":"transform","id":"badge","matrix":[2,0,0,1,3,-2]}),
            timeline(),
            json!({"op":"set_key","id":"badge","frame":3,"x":8,"y":18,"rotation":-90,"scale_x":2}),
            json!({"op":"set_key","id":"badge","frame":15,"x":12,"y":22,"rotation":270,"scale_y":-0.5}),
            json!({"op":"set_key","id":"badge","frame":9,"anchor_x":2}),
        ]).unwrap();
        let original = doc.inspect();
        let sampled = doc.sample_frame(9).unwrap();
        let layer = &sampled["layers"][0];
        assert_eq!(layer["x"], 10.0);
        assert_eq!(layer["y"], 20.0);
        assert_eq!(
            layer["motion"],
            json!({"rotation":90.0,"scale_x":2.0,"scale_y":-0.5,"anchor_x":2.0,"anchor_y":3.0})
        );
        assert_eq!(layer["transform"], json!([0.0, 2.0, 1.0, 0.0, 4.0, -3.0]));
        assert_eq!(
            doc.sample_frame(23).unwrap()["layers"][0]["motion"]["rotation"],
            270.0
        );
        let (_, reopened) = native_roundtrip(&doc, &original);
        assert_eq!(reopened.sample_frame(9).unwrap(), sampled);
        assert!(
            doc.edit(&[json!({"op":"set_key","id":"badge","frame":9,"rotation":null})])
                .is_err()
        );
        assert_eq!(doc.inspect(), original);
    }

    #[test]
    fn exact_non_midpoint_scale_crossing_collapses_clip_and_its_contents() {
        let mut doc = Document::new(48, 48).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"mask","kind":"rectangle","x":12,"y":12,"width":16,"height":16}),
            json!({"op":"create","id":"art","kind":"rectangle","x":0,"y":0,"width":48,"height":48,"fill":"#ff6535"}),
            json!({"op":"group","id":"group","members":["mask","art"]}),
            json!({"op":"clip","id":"group","mask":"mask"}),
            timeline(),
            json!({"op":"set_key","id":"mask","frame":3,"scale_x":1}),
            json!({"op":"set_key","id":"mask","frame":15,"scale_x":-2}),
        ]).unwrap();
        let collapsed = doc.sample_frame(7).unwrap();
        assert_eq!(collapsed["layers"][0]["motion"]["scale_x"], 0.0);
        assert_eq!(collapsed["layers"][0]["visible"], false);
        assert_eq!(collapsed["groups"][0]["visible"], false);
        for frame in [6, 7, 8] {
            let png = doc
                .at_frame(frame)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap();
            let pixmap = Pixmap::decode_png(&png).unwrap();
            assert_eq!(
                pixmap.pixels().iter().any(|pixel| pixel.alpha() > 0),
                frame != 7
            );
        }
        assert!(doc.groups[0].visible);
    }

    #[test]
    fn spans_trim_and_move_whole_key_tracks_atomically() {
        let mut doc = document();
        doc.edit(&[json!({"op":"select","id":"badge"})]).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":24}),
            json!({"op":"set_key","id":"badge","frame":2,"x":6,"easing":{"x":"hold"}}),
            json!({"op":"set_key","id":"badge","frame":17,"x":25}),
            json!({"op":"set_span","id":"@selection","start":5,"end":16}),
        ])
        .unwrap();
        let base = doc.inspect();
        for (frame, active) in [
            (0, false),
            (4, false),
            (5, true),
            (15, true),
            (16, false),
            (23, false),
        ] {
            let value = doc.sample_frame(frame).unwrap();
            assert_eq!(value["layers"][0]["visible"], active);
            assert_eq!(value["layers"][0]["span"], json!({"start":5,"end":16}));
            assert_eq!(
                value["layers"][0]["keyframes"],
                base["layers"][0]["keyframes"]
            );
        }
        assert_eq!(base["layers"][0]["visible"], true);
        for invalid in [
            json!({"op":"move_span","id":"badge","start":2}),
            json!({"op":"move_span","id":"badge","start":12}),
            json!({"op":"clear_span","id":"badge","unexpected":true}),
            json!({"op":"set_span","id":"badge","start":8,"end":8}),
            json!({"op":"set_span","id":"badge","start":0,"end":25}),
            json!({"op":"set_timeline","fps":24,"frames":17}),
        ] {
            assert!(doc.edit(&[invalid]).is_err());
            assert_eq!(doc.inspect(), base);
        }
        doc.edit(&[json!({"op":"move_span","id":"badge","start":8})])
            .unwrap();
        let moved = doc.inspect();
        assert_eq!(moved["layers"][0]["span"], json!({"start":8,"end":19}));
        assert_eq!(
            moved["layers"][0]["keyframes"][0],
            json!({"frame":5,"x":6.0,"easing":{"x":"hold"}})
        );
        assert_eq!(moved["layers"][0]["keyframes"][1]["frame"], 20);
        assert!(
            doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":20})])
                .is_err()
        );
        doc.edit(&[json!({"op":"clear_span","id":"badge"})])
            .unwrap();
        assert!(doc.inspect()["layers"][0].get("span").is_none());
        assert_eq!(doc.sample_frame(0).unwrap()["layers"][0]["visible"], true);
    }

    #[test]
    fn spans_are_checked_in_saved_state_and_cannot_edit_locked_artwork() {
        let mut doc = document();
        assert!(
            doc.edit(&[json!({"op":"set_span","id":"badge","start":0,"end":2})])
                .is_err()
        );
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":24}),
            json!({"op":"set_span","id":"badge","start":20,"end":24}),
            json!({"op":"set","id":"badge","locked":true}),
        ])
        .unwrap();
        let saved = serde_json::to_value(&doc).unwrap();
        for invalid in [
            json!({"op":"set_span","id":"badge","start":1,"end":5}),
            json!({"op":"clear_span","id":"badge"}),
            json!({"op":"move_span","id":"badge","start":2}),
            json!({"op":"split_layer","id":"badge","new_id":"part","frame":21}),
            json!({"op":"set_timeline","fps":24,"frames":23}),
        ] {
            assert!(doc.edit(&[invalid]).is_err());
            assert_eq!(serde_json::to_value(&doc).unwrap(), saved);
        }
        let loaded: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(loaded.inspect(), doc.inspect());
        for span in [
            json!(null),
            json!({"start":5,"end":5}),
            json!({"start":0,"end":25}),
            json!({"start":0,"end":2,"extra":0}),
        ] {
            let mut malformed = saved.clone();
            malformed["layers"][0]["span"] = span;
            assert!(serde_json::from_value::<Document>(malformed).is_err());
        }
        let mut no_timeline = saved;
        no_timeline.as_object_mut().unwrap().remove("timeline");
        assert!(serde_json::from_value::<Document>(no_timeline).is_err());
    }

    #[test]
    fn split_keeps_root_paint_order_and_continuity() {
        let mut doc = document();
        doc.edit(&[
            json!({"op":"create","id":"above","kind":"rectangle","x":80,"y":4,"width":3,"height":3,"fill":"#21a39b"}),
            json!({"op":"set_timeline","fps":24,"frames":12}),
            json!({"op":"set_key","id":"badge","frame":3,"x":6}),
            json!({"op":"set_key","id":"badge","frame":10,"x":25}),
        ]).unwrap();
        let base = doc.clone();
        for invalid in [
            json!({"op":"split_layer","id":"badge","new_id":"part","frame":0}),
            json!({"op":"split_layer","id":"badge","new_id":"part","frame":12}),
            json!({"op":"split_layer","id":"badge","new_id":"above","frame":6}),
            json!({"op":"split_layer","id":"badge","new_id":"@selection","frame":6}),
        ] {
            assert!(doc.edit(&[invalid]).is_err());
            assert_eq!(doc.inspect(), base.inspect());
        }
        doc.edit(&[json!({"op":"split_layer","id":"badge","new_id":"part","frame":6})])
            .unwrap();
        let view = doc.inspect();
        assert_eq!(view["selection"], "part");
        assert_eq!(view["layers"][0]["id"], "badge");
        assert_eq!(view["layers"][1]["id"], "part");
        assert_eq!(view["layers"][2]["id"], "above");
        assert_eq!(view["layers"][0]["span"], json!({"start":0,"end":6}));
        assert_eq!(view["layers"][1]["span"], json!({"start":6,"end":12}));
        assert_eq!(
            view["layers"][0]["keyframes"],
            view["layers"][1]["keyframes"]
        );
        for frame in 0..12 {
            let rendered = |source: &Document| {
                source
                    .at_frame(frame)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap()
            };
            assert_eq!(rendered(&doc), rendered(&base));
        }
    }

    #[test]
    fn inactive_masks_hide_their_nested_group_without_changing_base_visibility() {
        let mut doc = document();
        doc.edit(&[
            json!({"op":"create","id":"mask","kind":"rectangle","x":8,"y":12,"width":16,"height":12}),
            json!({"op":"create","id":"outerfill","kind":"rectangle","x":80,"y":12,"width":8,"height":8,"fill":"#ff0000"}),
            json!({"op":"group","id":"inside","members":["mask","badge"]}),
            json!({"op":"clip","id":"inside","mask":"mask"}),
            json!({"op":"group","id":"outside","members":["inside","outerfill"]}),
            json!({"op":"set_timeline","fps":24,"frames":12}),
            json!({"op":"set_span","id":"mask","start":2,"end":7}),
        ]).unwrap();
        assert!(
            doc.edit(&[json!({"op":"split_layer","id":"badge","new_id":"bad","frame":5})])
                .is_err()
        );
        for (frame, active) in [(1, false), (2, true), (6, true), (7, false)] {
            let sample = doc.at_frame(frame).unwrap();
            let pixels = Pixmap::decode_png(&sample.render_png(None, 1, None).unwrap()).unwrap();
            assert_eq!(pixels.pixel(10, 14).unwrap().alpha() > 0, active);
            assert_eq!(pixels.pixel(82, 14).unwrap().alpha(), 255);
        }
        assert!(doc.groups.iter().all(|group| group.visible));
    }
}
