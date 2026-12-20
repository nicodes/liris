mod search;

use serde::{Deserialize, Serialize};

use super::{EasingPreset, KeyEasing, KeyProperty, Keyframe, TimingCurve};
use crate::{
    Artboard, Document, ProjectError, ProjectFile, Shape,
    png_render::{PngPlan, encode_png},
};
use search::{Image, Match, Template};

pub const POINT_TRACK_MAX_FRAMES: u32 = 120;
const MAX_AREA: u64 = 2_200_000;
const MAX_RENDER_PIXELS: u64 = 72_000_000;
const MAX_SVG_WORK: usize = 32 * 1024 * 1024;
const MAX_SEARCH_RADIUS: u32 = 18;

fn default_search() -> u32 {
    12
}
fn default_score() -> f64 {
    0.82
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointTrackOptions {
    pub source: String,
    pub board: String,
    pub anchor: u32,
    pub point: [u32; 2],
    pub from: u32,
    pub through: u32,
    #[serde(default = "default_search")]
    pub search_radius: u32,
    #[serde(default = "default_score")]
    pub minimum_score: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum PointTrackApplication {
    Follow {
        target: String,
        #[serde(default)]
        align: bool,
    },
    Stabilize,
}

impl PointTrackApplication {
    fn target<'a>(&'a self, source: &'a str) -> &'a str {
        match self {
            Self::Follow { target, .. } => target,
            Self::Stabilize => source,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointTrackRequest {
    pub options: PointTrackOptions,
    #[serde(default)]
    pub application: Option<PointTrackApplication>,
    #[serde(default)]
    pub replace: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum TrackStatus {
    Anchor,
    Tracked,
    LowScore,
    Ambiguous,
    Unreached,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Sample {
    frame: u32,
    pixel: Option<[u32; 2]>,
    point: Option<[f64; 2]>,
    score: Option<f64>,
    status: TrackStatus,
}

#[derive(Debug, Serialize)]
struct PlannedKeys {
    target: String,
    frames: Vec<PositionKey>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    boundary_keys: Vec<PositionKey>,
    replace_frames: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct PositionKey {
    frame: u32,
    x: Option<f64>,
    y: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct PointTrackPlan {
    width: u32,
    height: u32,
    board: String,
    anchor: u32,
    samples: Vec<Sample>,
    complete: bool,
    keys: Option<PlannedKeys>,
    application_error: Option<String>,
}

struct Renderer {
    document: Document,
    board: Artboard,
    width: u32,
    height: u32,
    remaining_pixels: u64,
    svg_work: usize,
}

impl Renderer {
    fn new(document: &Document, source: &str, board: &str) -> Result<Self, String> {
        document.require_timeline()?;
        document.require_root_layer(source, "track")?;
        let layer = &document.layers[document.layer_index(source)?];
        if !matches!(layer.kind, Shape::Raster)
            || layer.raster.is_none()
            || !layer.visible
            || !matches!(layer.blend, crate::Blend::Normal)
            || document.expressions.contains_key(source)
            || document.multicam.is_some()
            || document.motion_scene.is_some()
        {
            return Err("Tracking needs visible root raster footage with normal blending and no camera, multicam, or expressions".into());
        }
        let board = document
            .artboards()
            .iter()
            .find(|item| item.id == board)
            .cloned()
            .ok_or("Unknown tracking artboard")?;
        let mut isolated = Document::new_sized(document.width, document.height)?;
        isolated.layers.push(layer.clone());
        isolated.assets = document.assets.clone();
        isolated.timeline = document.timeline;
        isolated.artboards = Some(vec![board.clone()]);
        isolated.retain_board_color_modes();
        isolated.artwork_views.clear();
        let png = PngPlan::new(&isolated, Some(&board.id), 1, None)?;
        if png.pixels > MAX_AREA {
            return Err(format!(
                "Tracking supports artboards up to {MAX_AREA} output pixels per frame"
            ));
        }
        Ok(Self {
            width: png.width,
            height: png.height,
            document: isolated,
            board,
            remaining_pixels: MAX_RENDER_PIXELS,
            svg_work: MAX_SVG_WORK,
        })
    }

    fn render(&mut self, frame: u32) -> Result<Vec<u8>, String> {
        let evaluated = self.document.at_frame(frame)?;
        let png = PngPlan::new(&evaluated, Some(&self.board.id), 1, None)?;
        self.remaining_pixels = self.remaining_pixels.checked_sub(png.pixels.max(png.source_pixels))
            .ok_or("Tracking covers too many rendered pixels. Shorten the range or select a smaller artboard.")?;
        png.render_pixels(&evaluated, Some(&mut self.svg_work))
    }

    fn point(&self, [x, y]: [u32; 2]) -> [f64; 2] {
        [
            self.board.x + f64::from(x) * self.board.width / f64::from(self.width),
            self.board.y + f64::from(y) * self.board.height / f64::from(self.height),
        ]
    }
}

impl ProjectFile {
    pub fn preview_point_track(
        &self,
        revision: u64,
        request: &PointTrackRequest,
    ) -> Result<PointTrackPlan, ProjectError> {
        let snapshot = self.read()?;
        if revision != snapshot.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .point_track_plan(request)
            .map_err(ProjectError::InvalidEdit)
    }

    pub fn point_track_frame(
        &self,
        revision: u64,
        source: &str,
        board: &str,
        frame: u32,
    ) -> Result<Vec<u8>, ProjectError> {
        let snapshot = self.read()?;
        if revision != snapshot.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        let mut renderer =
            Renderer::new(&snapshot.document, source, board).map_err(ProjectError::InvalidEdit)?;
        let pixels = renderer.render(frame).map_err(ProjectError::InvalidEdit)?;
        encode_png(renderer.width, renderer.height, pixels).map_err(ProjectError::InvalidEdit)
    }
}

impl Document {
    fn point_track_plan(&self, request: &PointTrackRequest) -> Result<PointTrackPlan, String> {
        let options = &request.options;
        let timeline = self.require_timeline()?;
        if options.from > options.anchor
            || options.anchor > options.through
            || options.through >= timeline.frames
            || options.through - options.from >= POINT_TRACK_MAX_FRAMES
            || options.from == options.through
        {
            return Err(format!(
                "Choose 2–{POINT_TRACK_MAX_FRAMES} frames within the timeline and an anchor in that range"
            ));
        }
        if !(1..=MAX_SEARCH_RADIUS).contains(&options.search_radius)
            || !(0.5..=0.98).contains(&options.minimum_score)
        {
            return Err(format!(
                "Search radius must be 1–{MAX_SEARCH_RADIUS} pixels and minimum score 0.5–0.98"
            ));
        }
        let mut renderer = Renderer::new(self, &options.source, &options.board)?;
        let source = &renderer.document.layers[0];
        if source
            .span
            .is_some_and(|span| !span.contains(options.from) || !span.contains(options.through))
        {
            return Err("Keep the tracking range inside the source clip's visible span".into());
        }
        let frames = u64::from(options.through - options.from + 1);
        if frames * u64::from(renderer.width) * u64::from(renderer.height) > MAX_RENDER_PIXELS {
            return Err("Tracking exceeds the render budget. Shorten the range or select a smaller artboard.".into());
        }
        let anchor = Image::new(
            renderer.width,
            renderer.height,
            renderer.render(options.anchor)?,
        );
        let feature = Template::new(&anchor, options.point)?;
        let mut samples = (options.from..=options.through)
            .map(|frame| Sample {
                frame,
                pixel: None,
                point: None,
                score: None,
                status: TrackStatus::Unreached,
            })
            .collect::<Vec<_>>();
        let at = |frame: u32| (frame - options.from) as usize;
        samples[at(options.anchor)] = Sample {
            frame: options.anchor,
            pixel: Some(options.point),
            point: Some(renderer.point(options.point)),
            score: Some(1.0),
            status: TrackStatus::Anchor,
        };
        let mut follow = |walk: &mut dyn Iterator<Item = u32>| -> Result<(), String> {
            let mut previous = options.point;
            for frame in walk {
                let image = Image::new(renderer.width, renderer.height, renderer.render(frame)?);
                let sample = &mut samples[at(frame)];
                match feature.find(
                    &image,
                    previous,
                    options.search_radius,
                    options.minimum_score,
                ) {
                    Match::Found { pixel, score } => {
                        previous = pixel;
                        sample.pixel = Some(pixel);
                        sample.point = Some(renderer.point(pixel));
                        sample.score = Some(score);
                        sample.status = TrackStatus::Tracked;
                    }
                    Match::Lost(score) => {
                        sample.status = TrackStatus::LowScore;
                        sample.score = score;
                        break;
                    }
                    Match::Ambiguous(score) => {
                        sample.status = TrackStatus::Ambiguous;
                        sample.score = Some(score);
                        break;
                    }
                }
            }
            Ok(())
        };
        follow(&mut (options.from..options.anchor).rev())?;
        follow(&mut (options.anchor + 1..=options.through))?;
        let complete = samples.iter().all(|sample| sample.point.is_some());
        let mut plan = PointTrackPlan {
            width: renderer.width,
            height: renderer.height,
            board: options.board.clone(),
            anchor: options.anchor,
            samples,
            complete,
            keys: None,
            application_error: None,
        };
        if let Some(application) = &request.application {
            match self.plan_track_keys(options, application, &plan) {
                Ok(keys) => plan.keys = Some(keys),
                Err(error) => plan.application_error = Some(error),
            }
        }
        Ok(plan)
    }

    fn plan_track_keys(
        &self,
        options: &PointTrackOptions,
        application: &PointTrackApplication,
        plan: &PointTrackPlan,
    ) -> Result<PlannedKeys, String> {
        if !plan.complete {
            return Err(
                "The track is incomplete. Re-mark the point or shorten the range before applying."
                    .into(),
            );
        }
        let target = application.target(&options.source);
        if matches!(application, PointTrackApplication::Follow { .. }) && target == options.source {
            return Err("Follow a point with a separate target, or choose Stabilize source".into());
        }
        let layer = &self.layers[self.unlocked_index(target)?];
        self.require_root_layer(target, "animate using point tracking")?;
        if layer.guide
            || !layer.visible
            || layer.instance.is_some()
            || layer.transform.is_some()
            || self.expressions.contains_key(target)
            || layer.keyframes.iter().any(|key| key.motion_path.is_some())
        {
            return Err("Point tracking requires a visible, non-instance target without a static transform, position expression, or motion path".into());
        }
        if matches!(application, PointTrackApplication::Stabilize)
            && layer
                .keyframes
                .iter()
                .any(|key| key.rotation.is_some() || key.scale_x.is_some() || key.scale_y.is_some())
        {
            return Err("Stabilization requires translation-only footage".into());
        }
        let timeline = self.require_timeline()?;
        let (start, end) = layer
            .span
            .map_or((0, timeline.frames), |span| (span.start, span.end));
        if options.from < start || options.through >= end {
            return Err("Keep the tracking range inside the target's visible span".into());
        }
        let axes = [KeyProperty::X, KeyProperty::Y];
        let mut boundary_keys = Vec::new();
        let outside = [
            (options.from > start).then(|| options.from - 1),
            (options.through + 1 < end).then_some(options.through + 1),
        ];
        for frame in outside.into_iter().flatten() {
            let sampled = layer.animation_sample(frame);
            let axis = |property: KeyProperty, baseline| {
                if !layer
                    .keyframes
                    .iter()
                    .any(|key| property.get(key).is_some())
                {
                    return Ok(Some(baseline));
                }
                if layer
                    .keyframes
                    .iter()
                    .any(|key| key.frame == frame && property.get(key).is_some())
                {
                    return Ok(None);
                }
                Err(format!(
                    "An existing position channel requires a boundary key at frame {frame} to preserve movement outside the selected range"
                ))
            };
            let x = axis(KeyProperty::X, sampled.x)?;
            let y = axis(KeyProperty::Y, sampled.y)?;
            if x.is_some() || y.is_some() {
                boundary_keys.push(PositionKey { frame, x, y });
            }
        }
        let replace_frames = layer
            .keyframes
            .iter()
            .filter(|key| {
                (options.from..=options.through).contains(&key.frame)
                    && axes.iter().any(|property| {
                        property.get(key).is_some() || property.easing(key).is_some()
                    })
            })
            .map(|key| key.frame)
            .collect();
        let anchor = plan.samples[(options.anchor - options.from) as usize]
            .point
            .expect("complete track");
        let base = layer.animation_sample(options.anchor);
        let frames = plan
            .samples
            .iter()
            .map(|sample| {
                let [x, y] = sample.point.expect("complete track");
                let [dx, dy] = [x - anchor[0], y - anchor[1]];
                let [x, y] = match application {
                    PointTrackApplication::Follow { align: true, .. } => [x, y],
                    PointTrackApplication::Follow { .. } => [base.x + dx, base.y + dy],
                    PointTrackApplication::Stabilize => {
                        let position = layer.animation_sample(sample.frame);
                        [position.x - dx, position.y - dy]
                    }
                };
                PositionKey {
                    frame: sample.frame,
                    x: Some(x),
                    y: Some(y),
                }
            })
            .collect::<Vec<_>>();
        for key in frames.iter().chain(&boundary_keys) {
            key.keyframe().validate(layer)?;
        }
        Ok(PlannedKeys {
            target: target.into(),
            frames,
            boundary_keys,
            replace_frames,
        })
    }

    pub(crate) fn apply_point_track(&mut self, request: &PointTrackRequest) -> Result<(), String> {
        if request.application.is_none() {
            return Err("Choose a follow target or stabilize the source".into());
        }
        let plan = self.point_track_plan(request)?;
        let keys = plan.keys.ok_or_else(|| {
            plan.application_error
                .unwrap_or("No position keys to apply".into())
        })?;
        if !keys.replace_frames.is_empty() && !request.replace {
            return Err(format!(
                "Explicitly allow replacement of {} existing position keys or curves",
                keys.replace_frames.len()
            ));
        }
        for key in keys.frames.into_iter().chain(keys.boundary_keys) {
            self.set_key(&keys.target, key.keyframe())?;
        }
        Ok(())
    }
}

impl PositionKey {
    fn keyframe(self) -> Keyframe {
        let mut easing = KeyEasing::default();
        let curve = Some(TimingCurve::Preset(EasingPreset::Linear));
        if self.x.is_some() {
            *KeyProperty::X.curve_mut(&mut easing) = curve.clone();
        }
        if self.y.is_some() {
            *KeyProperty::Y.curve_mut(&mut easing) = curve;
        }
        Keyframe {
            frame: self.frame,
            x: self.x,
            y: self.y,
            easing: Some(Box::new(easing)),
            ..Keyframe::default()
        }
    }
}
