use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::write::Lane;
use super::{AUDIO_MAX_END, Address, Channel, Document, Key, Mixer, render::Automation};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThinMixAutomation {
    track: String,
    lane: Lane,
    start: u32,
    end: u32,
    tolerance: f64,
}

#[derive(Default, Serialize)]
struct PeakError {
    deviation: f64,
    frame: Option<u32>,
}

impl PeakError {
    fn observe(&mut self, frame: u32, before: f64, after: f64) {
        let deviation = (before - after).abs();
        if deviation > self.deviation {
            self.deviation = deviation;
            self.frame = Some(frame);
        }
    }
}

fn thin_keys(keys: &[Key], tolerance: f64, retained: &mut Vec<Key>) {
    let first = keys[0].frame;
    let last = keys[keys.len() - 1].frame;
    if keys.len() == 2 {
        retained.push(keys[0]);
        return;
    }
    let endpoints = [keys[0], keys[keys.len() - 1]];
    let mut line = Automation::new(0., &endpoints, &[], first);
    // A piecewise-linear curve reaches its largest real-valued error at a knot.
    let mut knot_error = PeakError::default();
    let mut split = keys.len() / 2;
    for (index, key) in keys.iter().enumerate().skip(1).take(keys.len() - 2) {
        let previous = knot_error.deviation;
        knot_error.observe(key.frame, key.value, line.at(key.frame));
        if knot_error.deviation > previous {
            split = index;
        }
    }
    if knot_error.deviation <= tolerance {
        // Verify binary64 interpolation as actually used by the mixer, including
        // requests for zero deviation. A numerical split bisects the key list.
        let mut original = Automation::new(0., keys, &[], first);
        let mut line = Automation::new(0., &endpoints, &[], first);
        if (first..last).all(|frame| (original.at(frame) - line.at(frame)).abs() <= tolerance) {
            retained.push(keys[0]);
            return;
        }
        split = keys.len() / 2;
    }
    thin_keys(&keys[..=split], tolerance, retained);
    thin_keys(&keys[split..], tolerance, retained);
}

impl Document {
    fn plan_mix_thinning(&self, edit: &ThinMixAutomation) -> Result<(Channel, Value), String> {
        if self.timeline.is_some() {
            return Err("Mixer automation thinning requires an Audio project".into());
        }
        if edit.start >= edit.end || edit.end > AUDIO_MAX_END {
            return Err(
                "Thinning needs an increasing, half-open sample range within session limits".into(),
            );
        }
        let (unit, maximum) = match edit.lane {
            Lane::Gain => ("dB", 180.0),
            Lane::Pan => ("balance", 2.0),
        };
        if !(0.0..=maximum).contains(&edit.tolerance) {
            return Err(format!(
                "Thinning tolerance must be from 0 to {maximum} {unit}"
            ));
        }
        let address = Address::parse(&edit.track)?;
        let fallback = Mixer::default();
        let mixer = self.audio.as_ref().map_or(&fallback, |audio| &audio.mixer);
        if let Address::Bus(id) = address
            && !mixer.buses.contains_key(id)
        {
            return Err("Unknown mixer bus".into());
        }
        if let Address::Audio(id) = address {
            let routes = self.audio_mix_routes()?;
            let route = routes
                .iter()
                .find(|route| route.id == id)
                .ok_or("Unknown Audio mixer track")?;
            if route.locked {
                return Err("The Audio mixer track is locked".into());
            }
        }
        let channel = mixer.channel(address);
        let (base, keys, holds) = match edit.lane {
            Lane::Gain => (channel.gain_db, &channel.gain_keys, &channel.gain_holds),
            Lane::Pan => (channel.pan, &channel.pan_keys, &channel.pan_holds),
        };
        let first = keys.partition_point(|key| key.frame < edit.start);
        let end = keys.partition_point(|key| key.frame < edit.end);
        let selected = &keys[first..end];
        let mut retained = keys.clone();
        let mut raw_error = PeakError::default();
        let mut audible_error = PeakError::default();
        if selected.len() > 2 {
            retained.truncate(first);
            thin_keys(selected, edit.tolerance, &mut retained);
            retained.extend_from_slice(&keys[end - 1..]);
            if retained.len() != keys.len() {
                let left = keys[first].frame;
                let right = keys[end - 1].frame;
                let mut original = Automation::new(base, keys, &[], left);
                let mut simplified = Automation::new(base, &retained, &[], left);
                let mut rendered_before = Automation::new(base, keys, holds, left);
                let mut rendered_after = Automation::new(base, &retained, holds, left);
                for frame in left..right {
                    raw_error.observe(frame, original.at(frame), simplified.at(frame));
                    audible_error.observe(
                        frame,
                        rendered_before.at(frame),
                        rendered_after.at(frame),
                    );
                }
            }
        }
        if raw_error.deviation > edit.tolerance || audible_error.deviation > edit.tolerance {
            return Err("The computed automation change exceeds the requested tolerance".into());
        }
        let removed = keys.len() - retained.len();
        let report = json!({
            "track":edit.track,"lane":edit.lane,"start":edit.start,"end":edit.end,
            "tolerance":edit.tolerance,"unit":unit,"changed":removed != 0,
            "before_points":keys.len(),"after_points":retained.len(),
            "before_selected_points":selected.len(),"after_selected_points":selected.len()-removed,
            "removed":removed,"holds":holds.len(),"outside_peak_error":0.0,
            "peak_error":audible_error,"underlying_peak_error":raw_error,
            "anchors":[selected.first().map(|key| key.frame),selected.last().map(|key| key.frame)],
            "keys":retained,
        });
        let mut updated = channel.clone();
        match edit.lane {
            Lane::Gain => updated.gain_keys = retained,
            Lane::Pan => updated.pan_keys = retained,
        }
        Ok((updated, report))
    }

    pub(crate) fn preview_mix_thinning(&self, edit: &ThinMixAutomation) -> Result<Value, String> {
        self.plan_mix_thinning(edit).map(|(_, report)| report)
    }

    pub(crate) fn thin_mix_automation(&mut self, edit: ThinMixAutomation) -> Result<(), String> {
        let (channel, report) = self.plan_mix_thinning(&edit)?;
        if report["changed"] != true {
            return Err(
                "No automation keys can be removed at this tolerance in the selected range".into(),
            );
        }
        let address = Address::parse(&edit.track)?;
        self.audio
            .as_mut()
            .expect("thinning plan has saved keys")
            .mixer
            .set_channel(address, channel);
        Ok(())
    }
}
