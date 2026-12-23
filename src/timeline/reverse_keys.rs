use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Document, EasingPreset, KeyProperty, Keyframe, ProgressCurve, TimingCurve};

const MAX_KEYS: usize = 512;

/// Selected scalar keys on one layer of the main timeline.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoKeyReverse {
    pub id: String,
    keys: Vec<SelectedKey>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct SelectedKey {
    frame: u32,
    property: KeyProperty,
}

#[derive(Debug, Serialize)]
pub struct VideoKeyReverseReport {
    id: String,
    channels: Vec<Channel>,
}

#[derive(Debug, Serialize)]
struct Channel {
    property: KeyProperty,
    start: u32,
    end: u32,
    keys: Vec<ReflectedKey>,
}

#[derive(Debug, Serialize)]
struct ReflectedKey {
    from: u32,
    to: u32,
    value: f64,
    /// Outgoing curve on the destination key. Omission means linear.
    #[serde(skip_serializing_if = "Option::is_none")]
    easing: Option<TimingCurve>,
}

fn reflected(curve: Option<&TimingCurve>) -> Result<Option<TimingCurve>, String> {
    let point = |[x, y]: [f64; 2]| [1.0 - x, 1.0 - y];
    Ok(match curve {
        None | Some(TimingCurve::Preset(EasingPreset::Linear)) => None,
        Some(TimingCurve::Preset(EasingPreset::Hold)) => {
            return Err(
                "A hold inside the selected range cannot be reversed with continuous key timing"
                    .into(),
            );
        }
        Some(TimingCurve::Preset(preset)) => Some(TimingCurve::Preset(match preset {
            EasingPreset::EaseIn => EasingPreset::EaseOut,
            EasingPreset::EaseOut => EasingPreset::EaseIn,
            EasingPreset::BackIn => EasingPreset::BackOut,
            EasingPreset::BackOut => EasingPreset::BackIn,
            EasingPreset::BounceOut | EasingPreset::Spring => {
                return Err("A bounce or a spring inside the selected range cannot be reversed; choose another curve first".into());
            }
            EasingPreset::Linear
            | EasingPreset::Hold
            | EasingPreset::EaseInOut
            | EasingPreset::BackInOut => *preset,
        })),
        Some(TimingCurve::Cubic([x1, y1, x2, y2])) => {
            Some(TimingCurve::Cubic([1.0 - x2, 1.0 - y2, 1.0 - x1, 1.0 - y1]))
        }
        Some(TimingCurve::Points(curve)) => {
            let reversed = ProgressCurve {
                points: curve.points.iter().rev().copied().map(point).collect(),
                handles: curve.handles.as_ref().map(|handles| {
                    handles
                        .iter()
                        .rev()
                        .map(|&[a, b]| [point(b), point(a)])
                        .collect()
                }),
            };
            reversed.validate()?;
            Some(TimingCurve::Points(reversed))
        }
    })
}

struct Plan {
    index: usize,
    keys: Vec<Keyframe>,
    report: VideoKeyReverseReport,
}

impl Document {
    /// Reviews a per-property time reflection of selected saved keys.
    pub fn preview_video_key_reverse(
        &self,
        edit: &VideoKeyReverse,
    ) -> Result<VideoKeyReverseReport, String> {
        Ok(self.plan_video_key_reverse(edit)?.report)
    }

    fn plan_video_key_reverse(&self, edit: &VideoKeyReverse) -> Result<Plan, String> {
        let id = self.resolve_selection(&edit.id)?;
        self.require_root_layer(id, "reverse keys on")?;
        let index = self.unlocked_index(id)?;
        let timeline = self.require_timeline()?;
        let layer = &self.layers[index];
        if layer.guide
            || layer.adjustment.is_some()
            || layer.instance.is_some()
            || self.expressions.contains_key(id)
            || self.motion_controlled_layer(id)
            || self.has_motion_depth(id)
            || self.multicam.as_ref().is_some_and(|rig| rig.owns_layer(id))
        {
            return Err("Reverse keys on an ordinary top-level layer without controllers, expressions, guides or composition instances".into());
        }
        if !(2..=MAX_KEYS).contains(&edit.keys.len()) {
            return Err(format!("Select 2 to {MAX_KEYS} saved key channels"));
        }
        let selected: BTreeSet<_> = edit.keys.iter().copied().collect();
        if selected.len() != edit.keys.len() {
            return Err("Key selection contains a duplicate frame and property".into());
        }

        let mut by_property: BTreeMap<KeyProperty, Vec<&Keyframe>> = BTreeMap::new();
        let keys = &layer.keyframes;
        for key in selected {
            timeline.require_frame(key.frame)?;
            if key.property == KeyProperty::Shape {
                return Err("Time reversal supports scalar channels. Shape keys require a separate shape edit".into());
            }
            if layer.keep_area && matches!(key.property, KeyProperty::ScaleX | KeyProperty::ScaleY)
            {
                return Err("Reverse scale keys after disabling Keep area".into());
            }
            let index = keys
                .binary_search_by_key(&key.frame, |item| item.frame)
                .ok()
                .filter(|&i| key.property.get(&keys[i]).is_some())
                .ok_or_else(|| {
                    format!(
                        "Layer {:?} has no {} key at frame {}",
                        id,
                        key.property.name(),
                        key.frame
                    )
                })?;
            by_property
                .entry(key.property)
                .or_default()
                .push(&keys[index]);
        }

        let mut channels = Vec::new();
        for (property, chosen) in by_property {
            if chosen.len() < 2 {
                return Err(format!("Select at least two {} keys", property.name()));
            }
            let start = chosen[0].frame;
            let last = chosen[chosen.len() - 1];
            let end = last.frame;
            if matches!(property, KeyProperty::X | KeyProperty::Y)
                && keys.iter().any(|key| {
                    key.motion_path.as_ref().is_some_and(|path| {
                        key.frame <= end && key.frame + path.duration() >= start
                    })
                })
            {
                return Err("Cannot reverse position keys through an authored motion path".into());
            }
            let inside = keys.iter().filter(|key| {
                key.frame >= start && key.frame <= end && property.get(key).is_some()
            });
            if let Some(other) = inside.into_iter().find(|key| {
                chosen
                    .binary_search_by_key(&key.frame, |entry| entry.frame)
                    .is_err()
            }) {
                return Err(format!(
                    "Unselected {} key at frame {} is inside the reverse range. Include that key or choose a smaller range.",
                    property.name(),
                    other.frame
                ));
            }

            let mut reversed = Vec::with_capacity(chosen.len());
            for (i, key) in chosen.iter().enumerate().rev() {
                let easing = if let Some(previous) = i.checked_sub(1) {
                    reflected(property.easing(chosen[previous]))?
                } else {
                    // The outgoing curve beyond the selected interval belongs to the
                    // right-hand boundary, rather than to any reflected segment.
                    property.easing(last).cloned()
                };
                reversed.push(ReflectedKey {
                    from: key.frame,
                    to: start + (end - key.frame),
                    value: property.get(key).expect("selected scalar key"),
                    easing,
                });
            }
            channels.push(Channel {
                property,
                start,
                end,
                keys: reversed,
            });
        }

        let mut candidate: BTreeMap<u32, Keyframe> =
            keys.iter().map(|key| (key.frame, key.clone())).collect();
        for channel in &channels {
            for step in &channel.keys {
                candidate
                    .get_mut(&step.from)
                    .expect("selected key in candidate")
                    .remove(channel.property)?;
            }
        }
        for channel in &channels {
            for step in &channel.keys {
                let destination = candidate.entry(step.to).or_insert_with(|| Keyframe {
                    frame: step.to,
                    ..Default::default()
                });
                *channel.property.target(destination) = Some(step.value);
                if let Some(curve) = &step.easing {
                    *channel
                        .property
                        .curve_mut(destination.easing.get_or_insert_with(Default::default)) =
                        Some(curve.clone());
                }
            }
        }
        let keys = candidate
            .into_values()
            .filter(|key| !key.is_empty())
            .collect::<Vec<_>>();
        for key in &keys {
            key.validate(layer)?;
        }
        Ok(Plan {
            index,
            keys,
            report: VideoKeyReverseReport {
                id: id.to_owned(),
                channels,
            },
        })
    }

    pub(crate) fn reverse_video_keys(&mut self, edit: &VideoKeyReverse) -> Result<(), String> {
        let plan = self.plan_video_key_reverse(edit)?;
        self.layers[plan.index].keyframes = plan.keys;
        self.layers[plan.index].shape_cache.clear();
        Ok(())
    }
}
