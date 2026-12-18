use serde::{Deserialize, Serialize};

use super::{EasingPreset, KeyEasing, KeyProperty, Keyframe, TimingCurve};
use crate::{Document, ProjectEdit, ProjectError, ProjectFile};

pub const AUDIO_KEY_MAX_FRAMES: u32 = 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioKeyChannel {
    Left,
    Right,
    Both,
}

impl AudioKeyChannel {
    pub(super) const fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Both => 2,
        }
    }
}

pub(super) fn audio_levels(
    doc: &Document,
    frames: std::ops::Range<u32>,
    allow_silence: bool,
) -> Result<Vec<[f64; 3]>, String> {
    let timeline = doc.require_timeline()?;
    if frames.end > timeline.frames
        || frames.is_empty()
        || frames.end - frames.start > AUDIO_KEY_MAX_FRAMES
    {
        return Err(format!(
            "Audio levels require 1–{AUDIO_KEY_MAX_FRAMES} frames within the timeline"
        ));
    }
    if allow_silence && doc.current_audio_rate().is_none() {
        return Ok(vec![[0.0; 3]; frames.len()]);
    }
    let (num, den) = crate::animation_export::frame_rate(timeline.fps);
    let raw = doc.audio_frame_levels(frames, num, den)?;
    let percent = |value: f64| (value * 10_000.0).round() / 100.0;
    Ok(raw
        .into_iter()
        .map(|[left, right]| [percent(left), percent(right), percent((left + right) / 2.0)])
        .collect())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioKeyProperty {
    X,
    Y,
    Opacity,
    Rotation,
}

impl AudioKeyProperty {
    fn key(self) -> KeyProperty {
        match self {
            Self::X => KeyProperty::X,
            Self::Y => KeyProperty::Y,
            Self::Opacity => KeyProperty::Opacity,
            Self::Rotation => KeyProperty::Rotation,
        }
    }
}

/// Measure the project mix on a half-open timeline frame range.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioKeyOptions {
    pub from: u32,
    pub until: u32,
    pub target: String,
    pub property: AudioKeyProperty,
    pub channel: AudioKeyChannel,
    pub silence: f64,
    pub full: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioKeyRequest {
    pub revision: u64,
    pub options: AudioKeyOptions,
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Serialize)]
pub struct AudioKeyFrame {
    pub frame: u32,
    pub left: f64,
    pub right: f64,
    pub both: f64,
    pub value: f64,
}

#[derive(Debug, Serialize)]
pub struct AudioKeyPlan {
    pub frames: Vec<AudioKeyFrame>,
    pub replace_frames: Vec<u32>,
}

impl ProjectFile {
    pub fn preview_audio_keys(
        &self,
        request: &AudioKeyRequest,
    ) -> Result<AudioKeyPlan, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != request.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .audio_key_plan(&request.options)
            .map_err(ProjectError::InvalidEdit)
    }

    pub fn accept_audio_keys(
        &self,
        request: AudioKeyRequest,
    ) -> Result<crate::Snapshot, ProjectError> {
        self.update(
            Some(request.revision),
            ProjectEdit::AudioKeys(request.options, request.replace),
        )
    }
}

impl Document {
    fn audio_key_plan(&self, options: &AudioKeyOptions) -> Result<AudioKeyPlan, String> {
        let timeline = self.require_timeline()?;
        let index = self.unlocked_index(&options.target)?;
        let property = options.property.key();
        let layer = &self.layers[index];
        if options.until > timeline.frames
            || options.from >= options.until
            || options.until - options.from > AUDIO_KEY_MAX_FRAMES
        {
            return Err(format!(
                "Audio keys require 1–{AUDIO_KEY_MAX_FRAMES} frames within the timeline"
            ));
        }
        if matches!(
            property,
            KeyProperty::X | KeyProperty::Y | KeyProperty::Rotation
        ) && layer.keyframes.iter().any(|key| key.motion_path.is_some())
        {
            return Err(
                "Clear the layer's motion paths before generating audio keys for this property"
                    .into(),
            );
        }
        for value in [options.silence, options.full] {
            audio_key(options.from, property, value).validate(layer)?;
        }

        let raw = audio_levels(self, options.from..options.until, false)?;
        let frames = (options.from..options.until)
            .zip(raw)
            .map(|(frame, levels @ [left, right, both])| {
                let amount = levels[options.channel.index()] / 100.0;
                AudioKeyFrame {
                    frame,
                    left,
                    right,
                    both,
                    value: options.silence * (1.0 - amount) + options.full * amount,
                }
            })
            .collect();
        let replace_frames = layer
            .keyframes
            .iter()
            .filter(|key| {
                (options.from..options.until).contains(&key.frame)
                    && (property.get(key).is_some() || property.easing(key).is_some())
            })
            .map(|key| key.frame)
            .collect();
        Ok(AudioKeyPlan {
            frames,
            replace_frames,
        })
    }

    pub(crate) fn bake_audio_keys(
        &mut self,
        options: &AudioKeyOptions,
        replace: bool,
    ) -> Result<(), String> {
        let plan = self.audio_key_plan(options)?;
        if !replace && !plan.replace_frames.is_empty() {
            return Err(format!(
                "{} existing keys or easing values would be replaced. Preview them and explicitly allow replacement.",
                plan.replace_frames.len()
            ));
        }
        let property = options.property.key();
        for frame in plan.frames {
            self.set_key(
                &options.target,
                audio_key(frame.frame, property, frame.value),
            )?;
        }
        Ok(())
    }
}

fn audio_key(frame: u32, property: KeyProperty, value: f64) -> Keyframe {
    let mut easing = KeyEasing::default();
    *property.curve_mut(&mut easing) = Some(TimingCurve::Preset(EasingPreset::Linear));
    let mut key = Keyframe {
        frame,
        easing: Some(Box::new(easing)),
        ..Keyframe::default()
    };
    *property.target(&mut key) = Some(value);
    key
}
