use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AutomationPoint, PluginAutomation, ReviewedPluginBounce, digest};

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Copy,
    Move,
}

/// Request-relative offsets into one approved source WAV.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PluginAutomationTransfer {
    action: Action,
    parameter: u32,
    from: u32,
    to: u32,
    at: u32,
    #[serde(default)]
    replace: bool,
}

impl ReviewedPluginBounce {
    fn plan_automation_transfer(
        &self,
        edit: &PluginAutomationTransfer,
    ) -> Result<(PluginAutomation, Value), String> {
        let automation = self
            .automation()
            .ok_or("The request contains no plug-in automation")?;
        let frames = self.request.frames();
        if edit.from >= edit.to || edit.to > frames {
            return Err("Choose a nonempty half-open source range within the request".into());
        }
        let length = edit.to - edit.from;
        let end = edit
            .at
            .checked_add(length)
            .filter(|&end| end <= frames)
            .ok_or("The destination range exceeds the request length")?;
        if edit.from < end && edit.at < edit.to {
            return Err("Choose disjoint source and destination ranges for this parameter".into());
        }
        let original: BTreeMap<_, _> = automation
            .points
            .iter()
            .filter(|point| point.parameter == edit.parameter)
            .map(|point| (point.sample, point.value))
            .collect();
        let source_value = original
            .range(..=edit.from)
            .next_back()
            .map(|(_, &value)| value)
            .ok_or("No saved parameter value at or before the source start")?;
        if original.range(..=edit.at).next_back().is_none() {
            return Err("No saved parameter value at or before the destination start".into());
        }
        let moved = edit.action == Action::Move;
        let reset = if moved {
            Some(
                original
                    .range(..edit.from)
                    .next_back()
                    .map(|(_, &value)| value)
                    .ok_or("Move needs a saved parameter value strictly before the source start")?,
            )
        } else {
            None
        };
        let replaced: Vec<_> = original
            .range(edit.at..end)
            .map(|(&sample, &value)| AutomationPoint {
                sample,
                parameter: edit.parameter,
                value,
            })
            .collect();

        let mut lane = original.clone();
        lane.retain(|&sample, _| {
            !((edit.at..end).contains(&sample) || moved && (edit.from..edit.to).contains(&sample))
        });
        if let Some(value) = reset {
            lane.insert(edit.from, value);
        }
        let mut inserted = BTreeMap::from([(edit.at, source_value)]);
        for (&sample, &value) in original.range(edit.from..edit.to) {
            inserted.insert(edit.at + (sample - edit.from), value);
        }
        lane.extend(inserted.iter().map(|(&sample, &value)| (sample, value)));

        // Preserve the original event state immediately beyond each edited span.
        // An original event at a seam already provides its own restoration.
        let mut restored = BTreeMap::new();
        for seam in std::iter::once(end).chain(moved.then_some(edit.to)) {
            if seam == frames
                || (edit.at..end).contains(&seam)
                || moved && (edit.from..edit.to).contains(&seam)
                || original.contains_key(&seam)
            {
                continue;
            }
            let expected = original.range(..seam).next_back().map(|(_, &value)| value);
            let current = lane.range(..seam).next_back().map(|(_, &value)| value);
            if let Some(value) = expected.filter(|&value| Some(value) != current) {
                lane.insert(seam, value);
                restored.insert(seam, value);
            }
        }

        let points = |lane: &BTreeMap<u32, f64>| {
            lane.iter()
                .map(|(&sample, &value)| AutomationPoint {
                    sample,
                    parameter: edit.parameter,
                    value,
                })
                .collect::<Vec<_>>()
        };
        let mut result = automation.clone();
        result
            .points
            .retain(|point| point.parameter != edit.parameter);
        result.points.extend(points(&lane));
        result
            .points
            .sort_by_key(|point| (point.sample, point.parameter));
        result.validate(frames)?;
        let changed = result != *automation;
        let blocked = (!replaced.is_empty() && !edit.replace).then_some(
            "Destination already has parameter events. Review again with explicit replacement.",
        );
        let review_input =
            serde_json::to_vec(&("plugin-automation-transfer-v1", &self.request, edit))
                .map_err(|error| error.to_string())?;
        Ok((
            result,
            json!({
                "revision":self.request.revision, "track":self.request.track, "request_start":self.request.start,
                "frames":frames,"sample_rate":self.request.sample_rate,"action":edit.action,
                "parameter":edit.parameter, "effect":automation.effect, "format":automation.format,
                "plugin_sha256":automation.plugin_sha256, "review":digest(&review_input),
                "source":{"from":edit.from,"to":edit.to,"reset":reset},
                "destination":{"from":edit.at,"to":end,"events":points(&inserted),"replaced":replaced},
                "restoration":points(&restored), "changed":changed,"blocked":blocked,
            }),
        ))
    }

    pub fn preview_automation_transfer(
        &self,
        edit: &PluginAutomationTransfer,
    ) -> Result<Value, String> {
        self.plan_automation_transfer(edit)
            .map(|(_, report)| report)
    }

    pub fn transfer_automation(
        self,
        edit: &PluginAutomationTransfer,
        review: &str,
    ) -> Result<Vec<u8>, String> {
        let (automation, report) = self.plan_automation_transfer(edit)?;
        if report["review"].as_str() != Some(review) {
            return Err("Review the unchanged request and transfer before applying".into());
        }
        if let Some(blocked) = report["blocked"].as_str() {
            return Err(blocked.to_owned());
        }
        if report["changed"] != true {
            return Err("The selected transfer has no effect on saved events".into());
        }
        self.with_automation(Some(automation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::plugin_bounce::{PluginFormat, Request};

    fn request(points: &[(u32, u32, f64)]) -> ReviewedPluginBounce {
        ReviewedPluginBounce {
            input: Vec::new(),
            request: Request {
                version: 1,
                revision: 4,
                track: "audio-1".into(),
                start: 100,
                end: 164,
                sample_rate: 48_000,
                input_sha256: "a".repeat(64),
                automation: Some(PluginAutomation {
                    version: 1,
                    format: PluginFormat::Vst3,
                    effect: "A".repeat(32),
                    plugin_sha256: "b".repeat(64),
                    points: points
                        .iter()
                        .map(|&(sample, parameter, value)| AutomationPoint {
                            sample,
                            parameter,
                            value,
                        })
                        .collect(),
                }),
            },
        }
    }

    fn at(points: &[AutomationPoint], sample: u32, parameter: u32) -> Option<f64> {
        points
            .iter()
            .rev()
            .find(|point| point.sample <= sample && point.parameter == parameter)
            .map(|point| point.value)
    }

    #[test]
    fn transfer_restores_event_state_at_each_untouched_sample() {
        let reviewed = request(&[
            (0, 7, 0.5),
            (4, 7, 0.75),
            (7, 8, 0.2),
            (9, 7, 0.25),
            (14, 7, 0.625),
            (27, 7, 0.125),
            (31, 7, 1.0),
            (42, 8, 0.9),
        ]);
        let original = &reviewed.automation().unwrap().points;
        for action in [Action::Copy, Action::Move] {
            let mut edit = PluginAutomationTransfer {
                action,
                parameter: 7,
                from: 6,
                to: 14,
                at: 26,
                replace: false,
            };
            let blocked = reviewed.preview_automation_transfer(&edit).unwrap();
            assert!(blocked["blocked"].is_string());
            assert_eq!(blocked["destination"]["replaced"][1]["sample"], 31);
            edit.replace = true;
            let (result, report) = reviewed.plan_automation_transfer(&edit).unwrap();
            assert_ne!(blocked["review"], report["review"]);
            assert_eq!(report["request_start"], 100);
            assert_eq!(report["restoration"][0]["sample"], 34);
            for frame in 0..64 {
                let expected = if (26..34).contains(&frame) {
                    at(original, frame - 26 + 6, 7)
                } else if action == Action::Move && (6..14).contains(&frame) {
                    at(original, 5, 7)
                } else {
                    at(original, frame, 7)
                };
                assert_eq!(at(&result.points, frame, 7), expected, "frame {frame}");
                assert_eq!(at(&result.points, frame, 8), at(original, frame, 8));
            }
        }
    }

    #[test]
    fn transfer_refuses_unknown_state_and_keeps_adjacent_seams_ordered() {
        let reviewed = request(&[(2, 7, 0.5), (7, 7, 0.75), (14, 7, 0.125)]);
        let mut edit = PluginAutomationTransfer {
            action: Action::Move,
            parameter: 7,
            from: 0,
            to: 3,
            at: 12,
            replace: true,
        };
        assert!(
            reviewed
                .preview_automation_transfer(&edit)
                .unwrap_err()
                .contains("source start")
        );
        edit.from = 2;
        assert!(
            reviewed
                .preview_automation_transfer(&edit)
                .unwrap_err()
                .contains("strictly before")
        );
        edit.from = 6;
        edit.to = 9;
        edit.at = 1;
        assert!(
            reviewed
                .preview_automation_transfer(&edit)
                .unwrap_err()
                .contains("destination start")
        );
        for start in [3, 9, 61] {
            edit.at = start;
            let (result, _) = reviewed.plan_automation_transfer(&edit).unwrap();
            let old = &reviewed.automation().unwrap().points;
            for sample in 0..64 {
                let expected = if (start..start + 3).contains(&sample) {
                    at(old, sample - start + 6, 7)
                } else if (6..9).contains(&sample) {
                    at(old, 5, 7)
                } else {
                    at(old, sample, 7)
                };
                assert_eq!(
                    at(&result.points, sample, 7),
                    expected,
                    "start {start}, sample {sample}"
                );
            }
        }
    }
}
