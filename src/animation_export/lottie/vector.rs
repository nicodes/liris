mod groups;
mod shape_track;
mod shapes;

use super::{
    AnimationExport, AnimationOptions, Layers, LimitedOutput, check, fixed_transform, write_error,
};
use crate::{Document, Layer, Matrix, Shape, timeline::AnimationSample};
use serde_json::{Value, json};
use std::io::Write;

const MAX_LAYER_FRAMES: u64 = 240_000;
const MAX_TWEEN_VERTEX_SAMPLES: usize = 130_000;
const MAX_KEY_SCANS: u64 = 16_000_000;
const MAX_PATH_BYTES: usize = 512 * 1024;
const MAX_PATH_WORK: usize = 8 * 1024 * 1024;
const MAX_VECTOR_LAYERS: usize = 4096;
const MAX_COORDINATE: f64 = 1e12;

pub(super) fn write_scene(
    document: &Document,
    options: AnimationOptions<'_>,
    s: AnimationExport,
    output: &mut LimitedOutput,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    if document.has_draw_appearance() {
        return Err(
            "editable Lottie cannot preserve Draw patterns or live filters; choose rendered frames"
                .into(),
        );
    }
    if document.has_ink() {
        return write_scene(&document.project_ink()?, options, s, output, cancelled);
    }
    let boards = document.artboards();
    let board = options
        .board
        .map_or_else(
            || Some(&boards[0]),
            |id| boards.iter().find(|board| board.id == id),
        )
        .ok_or("unknown Lottie artboard")?;
    let scale = f64::from(options.scale);
    let position = [-board.x * scale, -board.y * scale, 0.0];
    require_numbers(position)?;
    let root_transform = fixed_transform(position, [scale * 100.0, scale * 100.0, 100.0], 0.0);
    let mut budget = Budget::default();
    if !document.groups.is_empty() {
        return groups::write(
            groups::Request {
                document,
                options,
                summary: s,
                root_transform,
                viewport: [
                    board.x,
                    board.y,
                    board.x + f64::from(s.width) / scale,
                    board.y + f64::from(s.height) / scale,
                ],
            },
            output,
            &mut budget,
            cancelled,
        );
    }
    write!(output, "],\"layers\":[").map_err(write_error)?;
    let mut layers = Layers::new(output);
    let mut index = 2;
    for layer in document.layers.iter().rev() {
        write_shape(
            &mut layers,
            layer,
            &mut index,
            &mut budget,
            Range::full(s),
            cancelled,
        )?;
    }
    write_end(&mut layers, root_transform, options.background, s, index)
}

#[derive(Clone, Copy)]
struct Range {
    start: u32,
    end: u32,
    origin: u32,
}

impl Range {
    fn full(s: AnimationExport) -> Self {
        Self {
            start: s.from,
            end: s.to + 1,
            origin: s.from,
        }
    }
    fn intersect(self, layer: &Layer) -> Self {
        if let Some(span) = layer.span {
            Self {
                start: self.start.max(span.start),
                end: self.end.min(span.end),
                ..self
            }
        } else {
            self
        }
    }
}

#[derive(Default)]
struct Budget {
    count: usize,
    work: u64,
    key_scans: u64,
    paths: usize,
    tween_vertices: usize,
}
impl Budget {
    fn layer(&mut self, layer: &Layer, range: Range) -> Result<(), String> {
        self.count += 1;
        if self.count > MAX_VECTOR_LAYERS {
            return Err(format!(
                "Lottie vector export exceeds {MAX_VECTOR_LAYERS} drawable layers"
            ));
        }
        self.work += if layer.keyframes.is_empty() {
            1
        } else {
            u64::from(range.end - range.start)
        };
        if self.work > MAX_LAYER_FRAMES {
            return Err("Lottie vector animation exceeds the layer sampling budget".into());
        }
        self.key_scans += u64::from(range.end - range.start) * layer.keyframes.len() as u64;
        if self.key_scans > MAX_KEY_SCANS {
            return Err("Lottie vector export exceeds its keyframe lookup budget; use frames mode for a shorter range".into());
        }
        if let Some(path) = &layer.d {
            let bytes = path.as_str().len();
            self.paths += bytes;
            if bytes > MAX_PATH_BYTES || self.paths > MAX_PATH_WORK {
                return Err(unsupported(
                    layer,
                    "path geometry exceeding its export budget",
                ));
            }
        }
        Ok(())
    }
}

fn write_shape(
    layers: &mut Layers<'_>,
    layer: &Layer,
    index: &mut u32,
    budget: &mut Budget,
    range: Range,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    check(cancelled)?;
    let range = range.intersect(layer);
    if range.start >= range.end || !layer.visible || layer.guide {
        return Ok(());
    }
    if layer.opacity == 0.0
        && layer
            .keyframes
            .iter()
            .all(|key| key.opacity.unwrap_or(0.0) == 0.0)
    {
        return Ok(());
    }
    if matches!(layer.kind, Shape::Raster) {
        return Err(unsupported(layer, "raster artwork or layer masks"));
    }
    if layer.typography.is_some() {
        return Err(unsupported(layer, "editable text (outline it first)"));
    }
    if !layer.blend.is_normal() {
        return Err(unsupported(layer, "non-normal blend modes"));
    }
    if layer.stroke_style.scaling != crate::stroke_style::StrokeScaling::Transform
        && layer.stroke != "none"
        && layer.stroke_width > 0.0
    {
        return Err(unsupported(layer, "fixed-width or uniform strokes"));
    }
    let tween = layer.has_shape_keys();
    if !tween && layer.fill == "none" && (layer.stroke == "none" || layer.stroke_width == 0.0) {
        return Ok(());
    }
    budget.layer(layer, range)?;
    let (motion, geometry) = if tween {
        let samples = shape_track::sample(layer, range, cancelled)?;
        budget.tween_vertices += samples.len() * samples[0].contour.vertices.len();
        if budget.tween_vertices > MAX_TWEEN_VERTEX_SAMPLES {
            return Err(unsupported(
                layer,
                "shape tween geometry exceeding the aggregate Lottie budget",
            ));
        }
        let motion = motion_properties(
            layer,
            samples.iter().map(|pose| &pose.motion),
            range.start - range.origin,
        )?;
        let geometry = shapes::tween_items(layer, &samples, range.origin)?;
        (motion, geometry)
    } else {
        (
            motion(layer, range.start, range.end, range.origin, cancelled)?,
            shapes::layer_items(layer, range.start..range.end, range.origin, cancelled)?,
        )
    };
    let name = layer.name.as_deref().unwrap_or(&layer.id);
    let parent = if layer.transform.is_some() {
        *index + 1
    } else {
        1
    };
    layers.write(&json!({
        "ddd":0,"ind":*index,"ty":4,"nm":name,"parent":parent,"sr":1,"ks":motion,"ao":0,
        "shapes":geometry,"ip":range.start-range.origin,"op":range.end-range.origin,"st":0,"bm":0,
    }))?;
    *index += 1;
    if let Some(matrix) = layer.transform {
        let transform = affine(matrix)
            .ok_or_else(|| unsupported(layer, "sheared or extreme affine transforms"))?;
        layers.write(&null(
            *index,
            Some(1),
            "Base transform",
            range.end - range.origin,
            transform,
        ))?;
        *index += 1;
    }
    Ok(())
}

fn write_end(
    layers: &mut Layers<'_>,
    root_transform: Value,
    background: Option<&str>,
    s: AnimationExport,
    index: u32,
) -> Result<(), String> {
    if let Some(background) = background {
        layers.write(&json!({
            "ddd":0,"ind":index,"ty":1,"nm":"Background","sc":background,"sw":s.width,"sh":s.height,
            "sr":1,"ks":fixed_transform([0.0;3],[100.0;3],0.0),"ao":0,"ip":0,"op":s.frames,"st":0,"bm":0,
        }))?;
    }
    layers.write(&null(1, None, "Stage", s.frames, root_transform))
}

fn null(index: u32, parent: Option<u32>, name: &str, frames: u32, transform: Value) -> Value {
    let mut layer = json!({"ddd":0,"ind":index,"ty":3,"nm":name,"sr":1,"ks":transform,"ao":0,"ip":0,"op":frames,"st":0,"bm":0});
    if let Some(parent) = parent {
        layer["parent"] = json!(parent);
    }
    layer
}

fn affine(matrix: Matrix) -> Option<Value> {
    let [a, b, c, d, x, y] = matrix.0;
    let first = a.hypot(b);
    let second = c.hypot(d);
    if first == 0.0 || second == 0.0 || !first.is_finite() || !second.is_finite() {
        return None;
    }
    let (cos, sin) = (a / first, b / first);
    if (cos * (c / second) + sin * (d / second)).abs() > 1e-10 {
        return None;
    }
    let sign = (cos * (d / second) - sin * (c / second)).signum();
    let scale = [first * 100.0, sign * second * 100.0, 100.0];
    require_numbers(scale.into_iter().chain([x, y])).ok()?;
    Some(fixed_transform([x, y, 0.0], scale, b.atan2(a).to_degrees()))
}

fn motion(
    layer: &Layer,
    start: u32,
    end: u32,
    origin: u32,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Value, String> {
    let stop = if layer.keyframes.is_empty() {
        start + 1
    } else {
        end
    };
    let samples = (start..stop)
        .map(|frame| {
            check(cancelled)?;
            Ok(layer.animation_sample(frame))
        })
        .collect::<Result<Vec<_>, String>>()?;
    motion_properties(layer, samples.iter(), start - origin)
}

fn motion_properties<'a>(
    layer: &Layer,
    samples: impl IntoIterator<Item = &'a AnimationSample>,
    offset: u32,
) -> Result<Value, String> {
    let mut position = Vec::new();
    let mut anchor = Vec::new();
    let mut scale = Vec::new();
    let mut rotation = Vec::new();
    let mut opacity = Vec::new();
    for sample in samples {
        let motion = sample.motion;
        let (ax, ay, sx, sy, r) = motion.map_or((0.0, 0.0, 1.0, 1.0, 0.0), |motion| {
            (
                motion.anchor_x,
                motion.anchor_y,
                motion.scale_x,
                motion.scale_y,
                motion.rotation,
            )
        });
        let p = [sample.x + ax, sample.y + ay, 0.0];
        let a = [ax, ay, 0.0];
        let s = [100.0 * sx, 100.0 * sy, 100.0];
        require_numbers(p.into_iter().chain(a).chain(s).chain([r]))
            .map_err(|_| unsupported(layer, "extreme motion coordinates"))?;
        position.push(p);
        anchor.push(a);
        scale.push(s);
        rotation.push([r]);
        opacity.push([if motion.is_some_and(|motion| motion.collapsed()) {
            0.0
        } else {
            sample.opacity * 100.0
        }]);
    }
    Ok(
        json!({"p":property(&position,offset),"a":property(&anchor,offset),"s":property(&scale,offset),
        "r":scalar(&rotation,offset),"o":scalar(&opacity,offset)}),
    )
}

fn scalar(samples: &[[f64; 1]], offset: u32) -> Value {
    if samples.iter().all(|sample| *sample == samples[0]) {
        json!({"a":0,"k":samples[0][0]})
    } else {
        animated(samples, offset)
    }
}

fn property<const N: usize>(samples: &[[f64; N]], offset: u32) -> Value
where
    [f64; N]: serde::Serialize,
{
    if samples.iter().all(|sample| *sample == samples[0]) {
        json!({"a":0,"k":samples[0]})
    } else {
        animated(samples, offset)
    }
}

fn animated<const N: usize>(samples: &[[f64; N]], offset: u32) -> Value
where
    [f64; N]: serde::Serialize,
{
    // Keep linear keys wherever a straight line represents the sampled
    // values. Nonlinear channels keep separate values at integer frames.
    let mut changes = vec![0];
    let mut first = 0;
    for last in 2..samples.len() {
        let duration = (last - first) as f64;
        let collinear = (0..N).all(|channel| {
            let a = samples[first][channel];
            let b = samples[first + 1][channel];
            let actual = samples[last][channel];
            let expected = (b - a).mul_add(duration, a);
            (actual - expected).abs()
                <= 1e-9_f64.max(4.0 * f64::EPSILON * actual.abs().max(expected.abs()))
        });
        if !collinear {
            first = last - 1;
            changes.push(first);
        }
    }
    changes.push(samples.len() - 1);
    let keys=changes.iter().enumerate().map(|(n,&i)|{
        if let Some(&next)=changes.get(n+1) {
            json!({"t":offset+i as u32,"s":samples[i],"e":samples[next],"o":{"x":0,"y":0},"i":{"x":1,"y":1}})
        }else {
            json!({"t":offset+i as u32,"s":samples[i]})
        }
    }).collect::<Vec<_>>();
    json!({"a":1,"k":keys})
}

pub(super) fn unsupported(layer: &Layer, reason: &str) -> String {
    format!(
        "Lottie vector export cannot preserve {reason} on layer {:?}; use frames mode",
        layer.id
    )
}

fn require_numbers(values: impl IntoIterator<Item = f64>) -> Result<(), String> {
    if values
        .into_iter()
        .any(|value| !value.is_finite() || value.abs() > MAX_COORDINATE)
    {
        return Err("Lottie vector coordinate exceeds the supported range; use frames mode".into());
    }
    Ok(())
}
