//! Synchronized source frames, explicit camera cuts and nondestructive SDR grades.
use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Document, Layer, presentation,
    raster::{Image, Raster, Sequence, decode_rgba, digest, encode_image},
};

use super::{LayerSpan, frame_sample};
mod flatten;

pub const MULTICAM_MAX_ANGLES: usize = 8;
pub const MULTICAM_MAX_CUTS: usize = 128;
pub const MULTICAM_MAX_PIXELS: u64 = 2_073_600;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grade {
    pub(super) exposure: f64,
    pub(super) contrast: f64,
    pub(super) saturation: f64,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            saturation: 100.0,
        }
    }
}

impl Grade {
    pub(crate) fn validate(self) -> Result<(), String> {
        if (-4.0..=4.0).contains(&self.exposure)
            && (-100.0..=100.0).contains(&self.contrast)
            && (0.0..=200.0).contains(&self.saturation)
        {
            Ok(())
        } else {
            Err("grade exposure must be between -4 and 4 stops, contrast between -100 and 100, and saturation between 0 and 200".into())
        }
    }

    pub(crate) fn is_neutral(&self) -> bool {
        self.exposure == 0.0 && self.contrast == 0.0 && self.saturation == 100.0
    }

    pub(crate) fn apply(self, rgba: &mut [u8]) {
        if self.is_neutral() {
            return;
        }
        let exposure = self.exposure.exp2();
        let contrast = 1.0 + self.contrast / 100.0;
        let saturation = self.saturation / 100.0;
        static INPUT: OnceLock<[f64; 256]> = OnceLock::new();
        static OUTPUT_CUTOFFS: OnceLock<[f64; 255]> = OnceLock::new();
        let input =
            INPUT.get_or_init(|| std::array::from_fn(|index| srgb_to_linear(index as f64 / 255.0)));
        // Half-step thresholds implement rounding without a per-pixel transfer curve.
        let cutoffs = OUTPUT_CUTOFFS.get_or_init(|| {
            std::array::from_fn(|index| srgb_to_linear((index as f64 + 0.5) / 255.0))
        });
        for pixel in rgba.chunks_exact_mut(4) {
            if pixel[3] == 0 {
                continue;
            }
            let rgb = std::array::from_fn::<_, 3, _>(|index| {
                (input[pixel[index] as usize] * exposure - 0.18) * contrast + 0.18
            });
            let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            for (index, channel) in rgb.into_iter().enumerate() {
                let value = luma + (channel - luma) * saturation;
                pixel[index] = cutoffs.partition_point(|&level| level <= value) as u8;
            }
        }
    }
}

fn srgb_to_linear(channel: f64) -> f64 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MulticamAngle {
    layer: String,
    #[serde(default)]
    offset: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    layer: String,
    name: String,
    offset: i32,
    restore_visible: bool,
    #[serde(default, skip_serializing_if = "Grade::is_neutral")]
    grade: Grade,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cut {
    frame: u32,
    angle: String,
    #[serde(default, skip_serializing_if = "Grade::is_neutral")]
    grade: Grade,
}

#[derive(Clone, Debug)]
pub(crate) struct RenderedFrame {
    layer: String,
    asset: String,
    image: Option<Image>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Multicam {
    id: String,
    fps: f64,
    angles: Vec<Camera>,
    cuts: Vec<Cut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MulticamEdit {
    Create {
        id: String,
        name: Option<String>,
        start: u32,
        end: u32,
        angles: Vec<MulticamAngle>,
        audio: Option<String>,
    },
    Switch {
        frame: u32,
        angle: String,
    },
    RemoveCut {
        frame: u32,
    },
    SetAngle {
        angle: String,
        layer: Option<String>,
        offset: Option<i32>,
        name: Option<String>,
    },
    SetGrade {
        angle: Option<String>,
        frame: Option<u32>,
        grade: Grade,
    },
    SetAudio {
        audio: Option<String>,
    },
    SetRange {
        start: u32,
        end: u32,
    },
    Remove {},
}

impl Multicam {
    pub(crate) fn owns_layer(&self, id: &str) -> bool {
        id == self.id || self.angles.iter().any(|angle| angle.layer == id)
    }

    fn camera(&self, id: &str) -> Result<&Camera, String> {
        self.angles
            .iter()
            .find(|angle| angle.layer == id)
            .ok_or_else(|| format!("unknown camera angle {id:?}"))
    }

    fn cut(&self, frame: u32) -> Option<&Cut> {
        self.cuts
            .partition_point(|cut| cut.frame <= frame)
            .checked_sub(1)
            .map(|index| &self.cuts[index])
    }
}

impl Document {
    fn multicam_source(&self, id: &str) -> Result<(&Layer, &Raster, &Sequence), String> {
        let layer = &self.layers[self.layer_index(id)?];
        let raster = layer
            .raster
            .as_ref()
            .ok_or_else(|| format!("camera {id:?} must be a timed raster source"))?;
        let sequence = raster
            .sequence
            .as_ref()
            .ok_or_else(|| format!("camera {id:?} must be a timed raster source"))?;
        if sequence.frame_hold.is_some() {
            return Err(format!(
                "Disable the frame hold before using camera {id:?} in multicam"
            ));
        }
        if raster.pixels() > MULTICAM_MAX_PIXELS || raster.mask.is_some() || raster.is_smart() {
            return Err(format!(
                "camera {id:?} requires an unmasked SDR raster up to {MULTICAM_MAX_PIXELS} pixels"
            ));
        }
        Ok((layer, raster, sequence))
    }

    fn multicam_program(&self) -> Result<(&Multicam, &Layer, LayerSpan), String> {
        let multicam = self
            .multicam
            .as_deref()
            .ok_or("this timeline has no multicam program")?;
        let layer = &self.layers[self.layer_index(&multicam.id)?];
        let span = layer
            .span
            .ok_or("multicam program needs a timed layer span")?;
        Ok((multicam, layer, span))
    }

    fn require_multicam_view(&self, layer: &Layer) -> Result<(), String> {
        if self.groups.iter().any(|group| {
            group.clip.as_deref() == Some(layer.id.as_str()) || group.members.contains(&layer.id)
        }) {
            return Err("multicam uses top-level layers outside masks and groups".into());
        }
        Ok(())
    }

    pub(crate) fn validate_multicam(&self) -> Result<(), String> {
        if self.multicam.is_none() {
            return Ok(());
        }
        let (project, layer, span) = self.multicam_program()?;
        let timeline = self.require_timeline()?;
        if project.fps != timeline.fps {
            return Err(
                "remove the multicam program before changing the timeline frame rate".into(),
            );
        }
        if !(2..=MULTICAM_MAX_ANGLES).contains(&project.angles.len())
            || !(1..=MULTICAM_MAX_CUTS).contains(&project.cuts.len())
        {
            return Err(format!(
                "multicam requires 2 to {MULTICAM_MAX_ANGLES} cameras and 1 to {MULTICAM_MAX_CUTS} cuts"
            ));
        }
        if project.cuts[0].frame != span.start
            || project.cuts.last().is_some_and(|cut| cut.frame >= span.end)
            || project
                .cuts
                .windows(2)
                .any(|pair| pair[0].frame >= pair[1].frame)
        {
            return Err(
                "multicam cuts must increase from the first frame within the program range".into(),
            );
        }
        self.require_multicam_view(layer)?;
        let output = layer
            .raster
            .as_ref()
            .ok_or("multicam program must use its raster output layer")?;
        if output.sequence.is_some()
            || output.mask.is_some()
            || output.is_smart()
            || output.original.is_some()
            || output.pixels() > MULTICAM_MAX_PIXELS
            || !layer.keyframes.is_empty()
        {
            return Err("multicam program raster must remain a plain, unkeyed output layer".into());
        }
        let mut names = BTreeSet::new();
        for camera in &project.angles {
            if camera.layer == project.id || !names.insert(camera.layer.as_str()) {
                return Err(
                    "multicam uses distinct camera sources and a separate output layer".into(),
                );
            }
            presentation::validate_name(&camera.name)?;
            camera.grade.validate()?;
            let (source, raster, _) = self.multicam_source(&camera.layer)?;
            self.require_multicam_view(source)?;
            if source.visible {
                return Err(format!(
                    "camera source {:?} is hidden while it belongs to a multicam program",
                    camera.layer
                ));
            }
            if self.has_linked_audio(&camera.layer) {
                return Err(format!(
                    "unlink audio from camera {:?} before adding it to a multicam program",
                    camera.layer
                ));
            }
            if (raster.width, raster.height) != (output.width, output.height) {
                return Err("multicam cameras must have identical source dimensions".into());
            }
        }
        for (index, cut) in project.cuts.iter().enumerate() {
            cut.grade.validate()?;
            let camera = project.camera(&cut.angle)?;
            let (_, _, sequence) = self.multicam_source(&cut.angle)?;
            let end = project
                .cuts
                .get(index + 1)
                .map_or(span.end, |next| next.frame);
            let first = i64::from(camera.offset) + i64::from(cut.frame - span.start);
            let last = i64::from(camera.offset) + i64::from(end - span.start);
            if first < 0 || last > sequence.frames.len() as i64 {
                return Err(format!(
                    "camera {:?} has no source coverage for program frames {}..{}",
                    camera.name, cut.frame, end
                ));
            }
        }
        if let Some(audio) = &project.audio {
            let rate = self
                .current_audio_rate()
                .ok_or("multicam audio must name an existing audio clip")?;
            let start = frame_sample(i64::from(span.start), rate, timeline.fps).round() as u32;
            let end = frame_sample(i64::from(span.end), rate, timeline.fps).round() as u32;
            self.require_multicam_audio(audio, start, end)?;
        }
        Ok(())
    }

    pub(crate) fn edit_multicam(&mut self, edit: MulticamEdit) -> Result<(), String> {
        match edit {
            MulticamEdit::Create {
                id,
                name,
                start,
                end,
                angles,
                audio,
            } => {
                if self.multicam.is_some() {
                    return Err("this timeline already has a multicam program".into());
                }
                if !(2..=MULTICAM_MAX_ANGLES).contains(&angles.len()) {
                    return Err(format!("choose 2 to {MULTICAM_MAX_ANGLES} camera sources"));
                }
                let span = LayerSpan { start, end };
                let timeline = self.require_timeline()?;
                span.validate(timeline)?;
                let mut cameras = Vec::with_capacity(angles.len());
                for angle in angles {
                    self.unlocked_index(&angle.layer)?;
                    let (layer, _, _) = self.multicam_source(&angle.layer)?;
                    cameras.push(Camera {
                        name: layer.name.clone().unwrap_or_else(|| angle.layer.clone()),
                        layer: angle.layer,
                        offset: angle.offset,
                        restore_visible: layer.visible,
                        grade: Grade::default(),
                    });
                }
                let first = &cameras[0];
                let (_, raster, sequence) = self.multicam_source(&first.layer)?;
                let index = usize::try_from(first.offset)
                    .map_err(|_| "first camera must cover the program's first frame")?;
                let mut raster = raster.clone();
                raster.asset = sequence
                    .frames
                    .get(index)
                    .ok_or("first camera must cover the program's first frame")?
                    .clone();
                raster.original = None;
                raster.sequence = None;
                raster.sampled_frame = None;
                let mut program = raster.into_layer(id.clone(), 0.0, 0.0);
                program.name =
                    presentation::parse_name(name.as_deref().unwrap_or("Multicam program"))?;
                program.span = Some(span);
                self.append(program)?;
                for camera in &cameras {
                    let index = self.layer_index(&camera.layer)?;
                    self.layers[index].visible = false;
                }
                self.multicam = Some(Arc::new(Multicam {
                    id,
                    fps: timeline.fps,
                    cuts: vec![Cut {
                        frame: start,
                        angle: first.layer.clone(),
                        grade: Grade::default(),
                    }],
                    angles: cameras,
                    audio,
                }));
            }
            MulticamEdit::Remove {} => {
                let (project, _, _) = self.multicam_program()?;
                let program = project.id.clone();
                self.unlocked_index(&program)?;
                let angles = project.angles.clone();
                self.multicam = None;
                for angle in angles {
                    let index = self.layer_index(&angle.layer)?;
                    self.layers[index].visible = angle.restore_visible;
                }
                self.delete_layer(&program)?;
            }
            change => self.update_multicam(change)?,
        }
        Ok(())
    }

    pub(crate) fn refresh_multicam_base(&mut self) -> Result<(), String> {
        if self.multicam.is_some() {
            let (project, _, _) = self.multicam_program()?;
            let program = self.layer_index(&project.id)?;
            let camera = project.camera(&project.cuts[0].angle)?;
            let (_, _, source) = self.multicam_source(&camera.layer)?;
            let asset = source.frames[camera.offset as usize].clone();
            self.layers[program]
                .raster
                .as_mut()
                .expect("validated program")
                .asset = asset;
        }
        Ok(())
    }

    fn update_multicam(&mut self, change: MulticamEdit) -> Result<(), String> {
        let (project, _, old_span) = self.multicam_program()?;
        let output_index = self.unlocked_index(&project.id)?;
        let timeline = self.require_timeline()?;
        let replacement = match &change {
            MulticamEdit::SetAngle {
                angle,
                layer: Some(layer),
                ..
            } if angle != layer => {
                if layer == &project.id || project.camera(layer).is_ok() {
                    return Err("replacement camera must use a separate timed picture layer".into());
                }
                Some((self.layer_index(angle)?, self.unlocked_index(layer)?))
            }
            _ => None,
        };
        let multicam = Arc::make_mut(self.multicam.as_mut().expect("program exists"));
        match change {
            MulticamEdit::Switch { frame, angle } => {
                multicam.camera(&angle)?;
                if !old_span.contains(frame) {
                    return Err("camera switch must lie within the multicam program".into());
                }
                match multicam.cuts.binary_search_by_key(&frame, |cut| cut.frame) {
                    Ok(index) => multicam.cuts[index].angle = angle,
                    Err(index) if multicam.cuts.len() < MULTICAM_MAX_CUTS => {
                        multicam.cuts.insert(
                            index,
                            Cut {
                                frame,
                                angle,
                                grade: Grade::default(),
                            },
                        );
                    }
                    Err(_) => {
                        return Err(format!("multicam permits at most {MULTICAM_MAX_CUTS} cuts"));
                    }
                }
            }
            MulticamEdit::RemoveCut { frame } => {
                let index = multicam
                    .cuts
                    .binary_search_by_key(&frame, |cut| cut.frame)
                    .map_err(|_| "no multicam cut at that frame")?;
                if index == 0 {
                    return Err("the first camera choice must stay at the program start".into());
                }
                multicam.cuts.remove(index);
            }
            MulticamEdit::SetAngle {
                angle,
                layer,
                offset,
                name,
            } => {
                let camera = multicam
                    .angles
                    .iter_mut()
                    .find(|camera| camera.layer == angle)
                    .ok_or_else(|| format!("unknown camera angle {angle:?}"))?;
                if let Some(name) = name {
                    camera.name =
                        presentation::parse_name(&name)?.ok_or("camera name cannot be empty")?;
                }
                if let Some(offset) = offset {
                    camera.offset = offset;
                }
                if let Some((previous, next)) = replacement {
                    let layer = layer.expect("a replacement source was selected");
                    self.layers[previous].visible = camera.restore_visible;
                    camera.restore_visible = self.layers[next].visible;
                    self.layers[next].visible = false;
                    camera.layer.clone_from(&layer);
                    for cut in &mut multicam.cuts {
                        if cut.angle == angle {
                            cut.angle.clone_from(&layer);
                        }
                    }
                }
            }
            MulticamEdit::SetGrade {
                angle: Some(angle),
                frame: None,
                grade,
            } => {
                let camera = multicam
                    .angles
                    .iter_mut()
                    .find(|camera| camera.layer == angle)
                    .ok_or_else(|| format!("unknown camera angle {angle:?}"))?;
                camera.grade = grade;
            }
            MulticamEdit::SetGrade {
                angle: None,
                frame: Some(frame),
                grade,
            } => {
                let cut = multicam
                    .cuts
                    .iter_mut()
                    .find(|cut| cut.frame == frame)
                    .ok_or("grading a cut requires its exact starting frame")?;
                cut.grade = grade;
            }
            MulticamEdit::SetGrade { .. } => return Err("grade one angle or one cut".into()),
            MulticamEdit::SetAudio { audio } => multicam.audio = audio,
            MulticamEdit::SetRange { start, end } => {
                let span = LayerSpan { start, end };
                span.validate(timeline)?;
                let mut first = multicam.cut(start).unwrap_or(&multicam.cuts[0]).clone();
                first.frame = start;
                multicam
                    .cuts
                    .retain(|cut| cut.frame > start && cut.frame < end);
                multicam.cuts.insert(0, first);
                for camera in &mut multicam.angles {
                    camera.offset = i32::try_from(
                        i64::from(camera.offset) + i64::from(start) - i64::from(old_span.start),
                    )
                    .map_err(|_| "multicam source offset overflows")?;
                }
                self.layers[output_index].span = Some(span);
            }
            MulticamEdit::Create { .. } | MulticamEdit::Remove {} => unreachable!(),
        }
        Ok(())
    }

    pub fn inspect_multicam(&self) -> Value {
        let Ok((project, _, span)) = self.multicam_program() else {
            return Value::Null;
        };
        json!({
            "id": project.id, "span": span, "audio": project.audio,
            "angles": project.angles.iter().map(|camera| {
                let frames = self.multicam_source(&camera.layer).map_or(0, |(_,_,source)| source.frames.len());
                json!({"id":camera.layer,"name":camera.name,"offset":camera.offset,"frames":frames,"grade":camera.grade})
            }).collect::<Vec<_>>(),
            "cuts": project.cuts.iter().map(|cut| json!({"frame":cut.frame,"angle":cut.angle,"grade":cut.grade})).collect::<Vec<_>>(),
        })
    }

    fn multicam_image(
        &self,
        frame: u32,
        preview_angle: Option<&str>,
    ) -> Result<(String, Option<Image>), String> {
        let (project, _, span) = self.multicam_program()?;
        if !span.contains(frame) {
            return Err("frame is outside the multicam program".into());
        }
        let cut = project
            .cut(frame)
            .ok_or("multicam has no camera at this frame")?;
        let camera = project.camera(preview_angle.unwrap_or(&cut.angle))?;
        let (_, _, sequence) = self.multicam_source(&camera.layer)?;
        let local = usize::try_from(i64::from(camera.offset) + i64::from(frame - span.start))
            .map_err(|_| "the angle has no media at this frame")?;
        let id = sequence
            .frames
            .get(local)
            .ok_or("the angle has no media at this frame")?;
        let segment_grade = if preview_angle.is_none() {
            cut.grade
        } else {
            Grade::default()
        };
        if camera.grade.is_neutral() && segment_grade.is_neutral() {
            return Ok((id.clone(), None));
        }
        let asset = self.asset_png(id).ok_or("missing multicam source frame")?;
        let (width, height, mut pixels) = decode_rgba(asset, true)?;
        camera.grade.apply(&mut pixels);
        segment_grade.apply(&mut pixels);
        let image = encode_image(width, height, pixels)?;
        Ok((digest(&image.png), Some(image)))
    }

    /// Returns the synchronized native program frame or a single camera preview.
    pub fn multicam_png(&self, frame: u32, angle: Option<&str>) -> Result<Arc<Vec<u8>>, String> {
        let (asset, rendered) = self.multicam_image(frame, angle)?;
        rendered
            .map(|image| image.png)
            .or_else(|| self.raster_png(&asset))
            .ok_or_else(|| "missing multicam preview frame".into())
    }

    pub(crate) fn evaluate_multicam(&mut self, frame: u32) -> Result<(), String> {
        self.multicam_frame = None;
        if self.multicam.is_none() {
            return Ok(());
        }
        let (project, layer, span) = self.multicam_program()?;
        if !layer.visible || !span.contains(frame) {
            return Ok(());
        }
        let layer = project.id.clone();
        let (asset, rendered) = self.multicam_image(frame, None)?;
        self.multicam_frame = Some(RenderedFrame {
            layer,
            asset,
            image: rendered,
        });
        Ok(())
    }

    pub(crate) fn multicam_display_asset(&self, layer: &str) -> Option<&str> {
        let frame = self.multicam_frame.as_ref()?;
        (frame.layer == layer).then_some(frame.asset.as_str())
    }

    pub(crate) fn multicam_frame_image(&self, asset: &str) -> Option<&Image> {
        let frame = self.multicam_frame.as_ref()?;
        (frame.asset == asset).then_some(frame.image.as_ref()?)
    }

    pub(crate) fn require_no_multicam_exchange(&self) -> Result<(), String> {
        if self.multicam.is_some() {
            Err("editable exchange cannot preserve multicam or its grades. Render a video or image sequence to share the finished appearance.".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
