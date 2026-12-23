//! Short words and numbers from finished measurements.
use serde_json::{Value, json};

use super::{Analysis, Channel, Listener, Masked, SEQUENCE_TICKS_PER_BAR, Section, spectrum};
use spectrum::{OCTAVE_NAMES, OCTAVES, Pitch, Thirds};

pub(super) const ROWS: usize = 40;
const FULL_ROWS: usize = 600;
/// A small speaker plays almost nothing below this third.
const PHONE_HZ: f64 = 150.0;
const LOW_HZ: f64 = 200.0;
const HIGH_HZ: f64 = 2_000.0;

pub(super) fn number(value: f64, scale: f64) -> Value {
    let rounded = (value * scale).round() / scale;
    json!(if rounded == 0.0 { 0.0 } else { rounded })
}

pub(super) fn tenth(value: impl Into<Option<f64>>) -> Value {
    value
        .into()
        .map_or(Value::Null, |value| number(value, 10.0))
}

pub(super) fn milli(value: f64) -> Value {
    number(value, 1000.0)
}

pub(super) fn decibels(power: f64) -> f64 {
    10.0 * power.max(1e-10).log10()
}

fn whole_db(power: f64) -> Value {
    json!(decibels(power).round() as i64)
}

pub(super) fn pitch_name(pitch: Pitch) -> String {
    let key = pitch.key().round();
    let cents = ((pitch.key() - key) * 100.0).round();
    let name = spectrum::note_name(key as i32);
    if cents.abs() < 10.0 {
        name
    } else {
        format!("{name}{cents:+}c")
    }
}

/// Low, middle and high level of a spectrum.
fn three_bands(thirds: &Thirds) -> [f64; 3] {
    let sum = |from: f64, to: f64| {
        thirds
            .iter()
            .enumerate()
            .filter(|(index, _)| (from..to).contains(&spectrum::third_hz(*index)))
            .map(|(_, power)| power)
            .sum()
    };
    [
        sum(0.0, LOW_HZ),
        sum(LOW_HZ, HIGH_HZ),
        sum(HIGH_HZ, f64::INFINITY),
    ]
}

fn strongest_octave(thirds: &Thirds, rate: u32) -> usize {
    let mut weighted = *thirds;
    for (power, weight) in weighted.iter_mut().zip(spectrum::third_weights(rate)) {
        *power *= weight;
    }
    spectrum::octaves(&weighted)
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(0, |(index, _)| index)
}

struct Stereo {
    correlation: Option<f64>,
    mono_loss_db: Option<f64>,
    offset: f64,
}

impl Analysis {
    /// Measurements as compact JSON. The full form adds every row.
    pub fn report(&self, full: bool) -> Value {
        let sections = self.sections(if full { FULL_ROWS } else { ROWS });
        let masked = self.masking(&sections);
        let mut rows = Vec::new();
        let mut missing_rows = Vec::new();
        for section in &sections {
            let tones = self.tones(*section);
            let kept = spectrum::fundamentals(&tones, if full { 6 } else { 3 });
            let pitches: Vec<String> = kept.into_iter().map(pitch_name).collect();
            let missing = self
                .missing_notes(*section, &tones)
                .into_iter()
                .map(spectrum::note_name)
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                missing_rows.push((*section, missing));
            }
            let [low, mid, high] = three_bands(&self.mean_bands(&self.listener, *section));
            let mut row = vec![json!(milli(self.seconds(section.from)))];
            row.extend(section.bar.map(|bar| json!(bar)));
            row.push(tenth(self.section_lufs(&self.listener, *section)));
            row.extend([low, mid, high].map(whole_db));
            row.push(json!(pitches.join(" ")));
            rows.push(row);
        }
        let mut columns = vec!["at"];
        columns.extend(self.clock.is_some().then_some("bar"));
        columns.extend(["lufs", "low", "mid", "high", "pitches"]);
        let mut report = json!({
            "from":milli(self.seconds(0)),
            "to":milli(self.seconds(self.frames.len())),
            "sample_rate":self.rate,
            "warnings":self.warnings(&sections, &masked, &missing_rows),
            "loudness":self.loudness(),
            "levels":{"columns":columns,"rows":rows},
            "hits":self.hit_report(full),
        });
        if !self.channels.is_empty() {
            report["tracks"] = self.tracks(&sections, &masked);
        }
        if full {
            report["bands"] = self.band_table(&sections);
            if self.channels.len() > 1 {
                report["loudest_track_in_band"] = self.leaders(&sections);
            }
            report["silences"] = json!(
                super::events::silences(&self.blocks)
                    .into_iter()
                    .map(|(from, to)| [self.block_time(from), self.block_time(to)].map(milli))
                    .collect::<Vec<_>>()
            );
        }
        report
    }

    fn block_time(&self, block: usize) -> f64 {
        self.seconds((block * (self.rate as usize / 100)).min(self.frames.len()))
    }

    /// "12.4 s (bar 7:1.8)", or only the seconds without a tempo.
    fn place(&self, frame: usize) -> String {
        let seconds = self.seconds(frame);
        self.bar_beat(frame).map_or_else(
            || format!("{seconds:.2} s"),
            |(bar, beat)| format!("{seconds:.2} s (bar {bar}:{beat:.2})"),
        )
    }

    fn rows_name(&self, first: Section, last: Section) -> String {
        match (first.bar, last.bar) {
            (Some(from), Some(_)) => {
                // The last row can hold several bars.
                let to = self
                    .bar_beat(last.to.saturating_sub(self.rate as usize / 20))
                    .map_or(from, |(bar, _)| bar);
                if from == to {
                    format!("bar {from}")
                } else {
                    format!("bars {from}-{to}")
                }
            }
            _ => format!(
                "{:.1}-{:.1} s",
                self.seconds(first.from),
                self.seconds(last.to)
            ),
        }
    }

    fn stereo(&self) -> Stereo {
        let (mut left, mut right, mut cross) = (0.0, 0.0, 0.0);
        let mut sums = [0.0; 2];
        for frame in &self.frames {
            let [l, r] = frame.map(f64::from);
            left += l * l;
            right += r * r;
            cross += l * r;
            sums[0] += l;
            sums[1] += r;
        }
        let count = self.frames.len().max(1) as f64;
        let power = left + right;
        Stereo {
            correlation: (left > 0.0 && right > 0.0).then(|| cross / (left * right).sqrt()),
            mono_loss_db: (power > 0.0).then(|| {
                // Mono of two equal channels has the level of each channel.
                -10.0 * ((power + 2.0 * cross) / (2.0 * power)).max(1e-10).log10()
            }),
            offset: sums
                .into_iter()
                .map(|sum: f64| (sum / count).abs())
                .fold(0.0, f64::max),
        }
    }

    /// Frames in runs at or above full scale, with the first position.
    fn clipping(&self) -> (usize, Option<usize>) {
        let flat = |value: f32| value.abs() >= 0.9999;
        let mut count = 0;
        let mut first = None;
        let mut run = 0;
        for (index, frame) in self.frames.iter().enumerate() {
            if frame.iter().any(|&sample| flat(sample)) {
                run += 1;
                let over = frame.iter().any(|sample| sample.abs() > 1.0);
                // One sample at full scale is a normalized peak, not a clip.
                if run >= 3 || over {
                    count += if run == 3 && !over { 3 } else { 1 };
                    first.get_or_insert(index + 1 - run);
                }
            } else {
                run = 0;
            }
        }
        (count, first)
    }

    fn loudness(&self) -> Value {
        let meter = &self.listener.meter;
        let summary = meter.report(0.0, 0.0);
        let stereo = self.stereo();
        let window = |value: Option<(f64, f64)>| {
            value.map_or(
                Value::Null,
                |(level, end)| json!({"lufs":tenth(level),"until":tenth(end + self.seconds(0))}),
            )
        };
        json!({
            "lufs":tenth(summary.integrated_lufs),
            "range_lu":tenth(meter.range_lu()),
            "loudest_3s":window(meter.max_short_term()),
            "loudest_400ms":window(meter.max_momentary()),
            "true_peak_db":tenth(summary.true_peak_dbtp),
            "true_peak_at":milli(self.seconds(meter.peak_frame() as usize)),
            "clipped_samples":self.clipping().0,
            "correlation":stereo.correlation.map(|value| number(value, 100.0)),
            "mono_loss_db":tenth(stereo.mono_loss_db),
        })
    }

    /// Loudness that a small speaker loses, in LU.
    fn phone_loss(&self, listener: &Listener) -> Option<f64> {
        let thirds = self.mean_bands(listener, self.whole());
        let (mut all, mut heard) = (0.0, 0.0);
        for (index, weight) in spectrum::third_weights(self.rate).into_iter().enumerate() {
            let power = thirds[index] * weight;
            all += power;
            if spectrum::third_hz(index) >= PHONE_HZ {
                heard += power;
            }
        }
        (all > 1e-9).then(|| 10.0 * (all / heard.max(1e-12)).log10())
    }

    fn warnings(
        &self,
        sections: &[Section],
        masked: &[Masked],
        missing: &[(Section, Vec<String>)],
    ) -> Vec<String> {
        let mut words = Vec::new();
        let summary = self.listener.meter.report(0.0, 0.0);
        if summary.integrated_lufs.is_none() {
            words.push("The range is silent, or shorter than 0.4 s, so it has no loudness.".into());
        }
        let (clipped, first) = self.clipping();
        if let Some(first) = first {
            words.push(format!(
                "{clipped} samples clip. The first is at {}.",
                self.place(first)
            ));
        } else if let Some(peak) = summary.true_peak_dbtp.filter(|peak| *peak > -0.95) {
            words.push(format!(
                "The true peak is {peak:.1} dB at {}. AAC or MP3 can clip above -1 dB.",
                self.place(self.listener.meter.peak_frame() as usize)
            ));
        }
        self.click_words(&mut words);
        if self.whole_end {
            let last = &self.blocks[self.blocks.len().saturating_sub(2)..];
            let level = decibels(last.iter().sum::<f64>() / last.len().max(1) as f64);
            if level > -60.0 {
                words.push(format!(
                    "The end is cut: the last 20 ms are at {level:.0} dB, not silent."
                ));
            }
        }
        for (from, to) in super::events::silences(&self.blocks) {
            let (start, end) = (self.block_time(from), self.block_time(to));
            if from == 0 {
                words.push(format!(
                    "The first {:.2} s are silent.",
                    end - self.seconds(0)
                ));
            } else if to >= self.blocks.len() {
                words.push(format!("Silent from {start:.2} s to the end."));
            } else {
                words.push(format!("Silent from {start:.2} s to {end:.2} s."));
            }
        }
        for masked in masked.iter().take(6) {
            words.push(format!(
                "{}: {} hides {} by {:.0} dB.",
                self.rows_name(sections[masked.rows.start], sections[masked.rows.end - 1]),
                masked.by,
                masked.track,
                masked.db
            ));
        }
        for (section, notes) in missing.iter().take(6) {
            words.push(format!(
                "{}: no tone at the written {}.",
                self.rows_name(*section, *section),
                notes.join(", ")
            ));
        }
        if let Some(loss) = self.phone_loss(&self.listener).filter(|loss| *loss > 6.0) {
            words.push(format!(
                "A phone speaker loses {loss:.0} LU: most of the sound is below {PHONE_HZ} Hz."
            ));
        }
        let mix = summary.integrated_lufs.unwrap_or(-70.0);
        for channel in self.channels.iter().filter(|channel| channel.source) {
            let level = channel.listener.meter.report(0.0, 0.0).integrated_lufs;
            if level.is_some_and(|level| level > mix - 12.0)
                && let Some(loss) = self
                    .phone_loss(&channel.listener)
                    .filter(|loss| *loss > 15.0)
            {
                words.push(format!(
                    "{} is {loss:.0} LU quieter on a phone speaker.",
                    channel.id
                ));
            }
        }
        let stereo = self.stereo();
        if let Some(loss) = stereo.mono_loss_db.filter(|loss| *loss > 4.0) {
            words.push(format!("Mono playback loses {loss:.1} dB."));
        }
        if stereo.offset > 0.005 {
            words.push(format!(
                "The signal is off center by {:.3}. Remove the DC offset.",
                stereo.offset
            ));
        }
        words
    }

    fn click_words(&self, words: &mut Vec<String>) {
        let near = |a: usize, b: usize| a.abs_diff(b) < self.rate as usize / 200;
        let sources = || self.channels.iter().filter(|channel| channel.source);
        let mut say = |name: &str, clicks: &[usize]| {
            let places: Vec<String> = clicks.iter().take(3).map(|&at| self.place(at)).collect();
            match clicks.len() {
                0 => {}
                1 => words.push(format!("{name} clicks at {}.", places[0])),
                count => words.push(format!(
                    "{name} clicks {count} times: {}{}.",
                    places.join(", "),
                    if count > 3 { ", ..." } else { "" }
                )),
            }
        };
        for channel in sources() {
            say(&channel.id, &channel.listener.clicks.found);
        }
        let own: Vec<usize> = self
            .listener
            .clicks
            .found
            .iter()
            .copied()
            .filter(|&at| {
                !sources().any(|channel| {
                    channel
                        .listener
                        .clicks
                        .found
                        .iter()
                        .any(|&other| near(at, other))
                })
            })
            .collect();
        say("The sound", &own);
    }

    /// Compares the starts that can be heard with the written starts or the grid.
    fn hit_report(&self, full: bool) -> Value {
        let ms = 1000.0 / f64::from(self.rate);
        let nearest = |frame: f64, others: &mut dyn Iterator<Item = f64>| {
            others
                .map(|other| (frame - other) * ms)
                .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                .filter(|error| error.abs() <= 60.0)
        };
        let written: Vec<f64> = self
            .hits
            .iter()
            .filter(|hit| hit.frame >= self.start)
            .map(|hit| f64::from(hit.frame - self.start))
            .collect();
        let errors: Vec<Option<f64>> = self
            .onsets
            .iter()
            .map(|onset| {
                let frame = onset.frame as f64;
                if self.from_project {
                    return nearest(frame, &mut written.iter().copied());
                }
                let clock = self.clock.as_ref()?;
                let step = SEQUENCE_TICKS_PER_BAR / 16;
                let slot = clock.tick(self.start + onset.frame as u32, self.rate) / step;
                nearest(
                    frame,
                    &mut [slot, slot + 1].into_iter().map(|slot| {
                        f64::from(clock.sample(slot * step, self.rate)) - f64::from(self.start)
                    }),
                )
            })
            .collect();
        let place = |frame: usize| {
            self.bar_beat(frame).map_or_else(
                || milli(self.seconds(frame)),
                |(bar, beat)| json!(format!("{bar}:{beat:.2}")),
            )
        };
        let mut report = json!({"heard":self.onsets.len()});
        let mut sizes: Vec<f64> = errors.iter().flatten().map(|error| error.abs()).collect();
        if !sizes.is_empty() {
            sizes.sort_by(f64::total_cmp);
            let at = |share: f64| sizes[((sizes.len() - 1) as f64 * share).round() as usize];
            report["error_ms"] = json!({"median":tenth(at(0.5)),"p90":tenth(at(0.9))});
            let mut late: Vec<(usize, f64)> = self
                .onsets
                .iter()
                .zip(&errors)
                .filter_map(|(onset, error)| error.map(|error| (onset.frame, error)))
                .filter(|(_, error)| error.abs() > 12.0)
                .collect();
            late.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            report["off_ms"] = json!(
                late.iter()
                    .take(8)
                    .map(|&(frame, error)| json!([place(frame), tenth(error)]))
                    .collect::<Vec<_>>()
            );
        }
        if self.from_project {
            let mut distinct = written.clone();
            distinct.dedup_by(|a, b| (*a - *b).abs() * ms < 10.0);
            let silent: Vec<Value> = distinct
                .iter()
                .filter(|&&frame| {
                    !self
                        .onsets
                        .iter()
                        .any(|onset| (onset.frame as f64 - frame).abs() * ms < 50.0)
                })
                .map(|&frame| place(frame as usize))
                .collect();
            report["written"] = json!(distinct.len());
            report["written_without_a_start"] = json!(silent.len());
            report["for_example"] = json!(silent.iter().take(5).collect::<Vec<_>>());
        }
        if full {
            report["columns"] = json!(["at", "place", "error_ms", "rise_db"]);
            report["rows"] = json!(
                self.onsets
                    .iter()
                    .zip(errors)
                    .map(|(onset, error)| json!([
                        milli(self.seconds(onset.frame)),
                        place(onset.frame),
                        tenth(error),
                        onset.rise_db.round() as i64,
                    ]))
                    .collect::<Vec<_>>()
            );
        }
        report
    }

    fn tracks(&self, sections: &[Section], masked: &[Masked]) -> Value {
        let rows: Vec<Value> = self
            .channels
            .iter()
            .filter_map(|channel| {
                let summary = channel.listener.meter.report(0.0, 0.0);
                let level = summary.integrated_lufs?;
                let thirds = self.mean_bands(&channel.listener, self.whole());
                let hidden: usize = masked
                    .iter()
                    .filter(|masked| masked.track == channel.id)
                    .map(|masked| masked.rows.len())
                    .sum();
                Some(json!([
                    channel.id,
                    tenth(level),
                    tenth(summary.true_peak_dbtp),
                    OCTAVE_NAMES[strongest_octave(&thirds, self.rate)],
                    (100.0 * hidden as f64 / sections.len() as f64).round() as i64,
                ]))
            })
            .collect();
        json!({
            "columns":["track","lufs","true_peak_db","strongest_band_hz","hidden_percent"],
            "rows":rows,
        })
    }

    fn band_table(&self, sections: &[Section]) -> Value {
        json!({
            "octaves_hz":OCTAVE_NAMES,
            "rows":sections
                .iter()
                .map(|section| {
                    spectrum::octaves(&self.mean_bands(&self.listener, *section)).map(whole_db)
                })
                .collect::<Vec<_>>(),
        })
    }

    fn leaders(&self, sections: &[Section]) -> Value {
        let sources: Vec<&Channel> = self
            .channels
            .iter()
            .filter(|channel| channel.source)
            .collect();
        let rows: Vec<Vec<Option<&str>>> = sections
            .iter()
            .map(|section| {
                let levels: Vec<[f64; OCTAVES]> = sources
                    .iter()
                    .map(|channel| spectrum::octaves(&self.mean_bands(&channel.listener, *section)))
                    .collect();
                (0..OCTAVES)
                    .map(|band| {
                        let (index, power) = levels
                            .iter()
                            .map(|level| level[band])
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(&b.1))?;
                        (power > 1e-7).then_some(sources[index].id.as_str())
                    })
                    .collect()
            })
            .collect();
        json!({"octaves_hz":OCTAVE_NAMES,"rows":rows})
    }

    /// What this sound changes against an earlier one.
    pub fn changes_since(&self, before: &Self) -> Value {
        let limit = 10.0_f32.powf(-100.0 / 20.0);
        let differs = |index: usize| {
            let at = |frames: &[[f32; 2]]| frames.get(index).copied().unwrap_or([0.0; 2]);
            let (new, old) = (at(&self.frames), at(&before.frames));
            (0..2).any(|channel| (new[channel] - old[channel]).abs() > limit)
        };
        let length = self.frames.len().max(before.frames.len());
        let first = (0..length).find(|&index| differs(index));
        let Some(first) = first else {
            return json!({"same_sound":true,"words":["The samples are equal."]});
        };
        let last = (0..length)
            .rev()
            .find(|&index| differs(index))
            .unwrap_or(first);
        let mut words = vec![format!(
            "The sound differs from {} to {}.",
            self.place(first),
            self.place(last)
        )];
        let meters = [self, before].map(|side| side.listener.meter.report(0.0, 0.0));
        let delta = |pick: fn(&crate::episode::audio::EpisodeAudioReport) -> Option<f64>| {
            Some(pick(&meters[0])? - pick(&meters[1])?)
        };
        let loudness = delta(|report| report.integrated_lufs);
        let peak = delta(|report| report.true_peak_dbtp);
        if let Some(change) = loudness.filter(|change| change.abs() >= 0.1) {
            words.push(format!(
                "It is {:.1} LU {}.",
                change.abs(),
                if change > 0.0 { "louder" } else { "quieter" }
            ));
        }
        let seconds =
            (self.frames.len() as f64 - before.frames.len() as f64) / f64::from(self.rate);
        if seconds.abs() > 0.001 {
            words.push(format!(
                "It is {:.3} s {}.",
                seconds.abs(),
                if seconds > 0.0 { "longer" } else { "shorter" }
            ));
        }
        self.start_words(before, &mut words);
        let mut report = json!({
            "same_sound":false,
            "lufs":tenth(loudness),
            "true_peak_db":tenth(peak),
        });
        let (rows, old_rows) = (self.sections(ROWS), before.sections(ROWS));
        if self.rate == before.rate && self.start == before.start {
            let mut table = Vec::new();
            for (section, _) in rows
                .iter()
                .zip(&old_rows)
                .filter(|(new, old)| new.from == old.from)
            {
                let level = |side: &Self| {
                    let section = Section {
                        to: section.to.min(side.frames.len()),
                        ..*section
                    };
                    let bands = three_bands(&side.mean_bands(&side.listener, section));
                    [
                        side.section_lufs(&side.listener, section).unwrap_or(-90.0),
                        decibels(bands[0]).max(-70.0),
                        decibels(bands[1]).max(-70.0),
                        decibels(bands[2]).max(-70.0),
                    ]
                };
                let (new, old) = (level(self), level(before));
                let change: [f64; 4] = std::array::from_fn(|index| new[index] - old[index]);
                if change.iter().any(|change| change.abs() >= 1.0) {
                    let mut row = vec![milli(self.seconds(section.from))];
                    row.extend(section.bar.map(|bar| json!(bar)));
                    row.extend(change.map(tenth));
                    table.push(row);
                }
            }
            let mut columns = vec!["at"];
            columns.extend(self.clock.is_some().then_some("bar"));
            columns.extend(["lufs", "low", "mid", "high"]);
            report["levels"] = json!({"columns":columns,"rows":table});
        }
        report["words"] = json!(words);
        report
    }

    fn start_words(&self, before: &Self, words: &mut Vec<String>) {
        let near = self.rate as usize / 40;
        let only = |side: &Self, other: &Self| -> Vec<usize> {
            side.onsets
                .iter()
                .map(|onset| onset.frame)
                .filter(|&frame| {
                    !other
                        .onsets
                        .iter()
                        .any(|onset| onset.frame.abs_diff(frame) < near)
                })
                .collect()
        };
        for (name, frames) in [("New", only(self, before)), ("Lost", only(before, self))] {
            if !frames.is_empty() {
                let places: Vec<String> = frames
                    .iter()
                    .take(4)
                    .map(|&frame| self.place(frame))
                    .collect();
                words.push(format!(
                    "{name} starts of hits: {} ({}{}).",
                    frames.len(),
                    places.join(", "),
                    if frames.len() > 4 { ", ..." } else { "" }
                ));
            }
        }
    }
}
