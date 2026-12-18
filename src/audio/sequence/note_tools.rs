use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Unbounded};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Note, SEQUENCE_MAX_BARS, SEQUENCE_MAX_NOTES, SEQUENCE_TICKS_PER_BAR, Sequence, Voice};
use crate::Document;

const MAX_TICKS: u32 = SEQUENCE_MAX_BARS * SEQUENCE_TICKS_PER_BAR;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum NoteTool {
    Quantize {
        #[serde(default = "default_grid")]
        grid: u32,
        #[serde(default = "full_strength")]
        strength: f64,
        #[serde(default)]
        ends: bool,
    },
    Transpose {
        semitones: i32,
    },
    Legato,
    Staccato {
        #[serde(default = "half_length")]
        factor: f64,
    },
    SetLength {
        length: u32,
    },
}

fn default_grid() -> u32 {
    24
}

fn full_strength() -> f64 {
    1.0
}

fn half_length() -> f64 {
    0.5
}

impl NoteTool {
    fn validate(self) -> Result<(), String> {
        match self {
            Self::Quantize { grid, strength, .. }
                if !(1..=MAX_TICKS).contains(&grid) || !(0.0..=1.0).contains(&strength) =>
            {
                Err("quantize requires a 1–6144 tick grid and strength between 0 and 1".into())
            }
            Self::Transpose { semitones } if !(-127..=127).contains(&semitones) => {
                Err("transpose requires a shift between -127 and 127 semitones".into())
            }
            Self::Staccato { factor } if !(0.0..=1.0).contains(&factor) => {
                Err("staccato requires a length factor between 0 and 1".into())
            }
            Self::SetLength { length } if !(1..=MAX_TICKS).contains(&length) => {
                Err("note length must be between 1 and 6144 ticks".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Serialize)]
struct NoteChange {
    id: String,
    before: Note,
    after: Note,
}

#[derive(Serialize)]
pub(super) struct ToolReport {
    op: &'static str,
    pattern: String,
    voice: Voice,
    notes: Vec<String>,
    tool: NoteTool,
    #[serde(skip_serializing_if = "Option::is_none")]
    applied_semitones: Option<i32>,
    clamped: Vec<String>,
    changes: Vec<NoteChange>,
}

fn nearest(value: u32, grid: u32) -> u32 {
    ((value + grid / 2) / grid) * grid
}

fn along(value: u32, target: u32, strength: f64) -> u32 {
    let delta = (f64::from(target) - f64::from(value)) * strength;
    (i64::from(value) + delta.round() as i64) as u32
}

impl Sequence {
    pub(super) fn apply_note_tool(
        &mut self,
        pattern_id: &str,
        notes: &[String],
        tool: NoteTool,
    ) -> Result<ToolReport, String> {
        tool.validate()?;
        if notes.is_empty() || notes.len() > SEQUENCE_MAX_NOTES {
            return Err("select at least one note in the pattern".into());
        }
        let selected: BTreeSet<_> = notes.iter().map(String::as_str).collect();
        if selected.len() != notes.len() {
            return Err("note selection contains duplicate IDs".into());
        }
        let index = self.pattern_index(pattern_id)?;
        let pattern = &mut self.patterns[index];
        let indexes: Vec<_> = pattern
            .notes
            .iter()
            .enumerate()
            .filter_map(|(index, note)| selected.contains(note.id.as_str()).then_some(index))
            .collect();
        if indexes.len() != selected.len() {
            return Err("note selection contains an unknown note ID".into());
        }
        let voice = pattern.notes[indexes[0]].voice;
        if indexes
            .iter()
            .any(|&index| pattern.notes[index].voice != voice)
        {
            return Err("select notes from one voice at a time".into());
        }
        let ticks = pattern.ticks();
        let mut report = ToolReport {
            op: "note_tool",
            pattern: pattern_id.into(),
            voice,
            notes: indexes
                .iter()
                .map(|&index| pattern.notes[index].id.clone())
                .collect(),
            tool,
            applied_semitones: None,
            clamped: Vec::new(),
            changes: Vec::new(),
        };
        if let NoteTool::Transpose { semitones } = tool {
            let (low, high) = indexes
                .iter()
                .map(|&index| i32::from(pattern.notes[index].key))
                .fold((127, 0), |(low, high), key| (low.min(key), high.max(key)));
            report.applied_semitones = Some(semitones.clamp(-low, 127 - high));
        }
        let onsets = if matches!(tool, NoteTool::Legato) {
            indexes
                .iter()
                .map(|&index| pattern.notes[index].start)
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::new()
        };
        for index in indexes {
            let note = &mut pattern.notes[index];
            let before = note.clone();
            let clamped = match tool {
                NoteTool::Quantize {
                    grid,
                    strength,
                    ends,
                } => {
                    let target_start = nearest(note.start, grid);
                    let start = along(note.start, target_start, strength);
                    let length = if ends {
                        let end = note.start + note.length;
                        let target_end = nearest(end, grid).max(target_start + grid);
                        along(end, target_end, strength)
                            .saturating_sub(start)
                            .max(1)
                    } else {
                        note.length
                    };
                    note.start = start.min(if ends { ticks - 1 } else { ticks - note.length });
                    note.length = length.min(ticks - note.start);
                    note.start != start || note.length != length
                }
                NoteTool::Transpose { semitones } => {
                    let applied = report.applied_semitones.expect("computed group transpose");
                    note.key = (i32::from(note.key) + applied) as u8;
                    applied != semitones
                }
                NoteTool::Legato => {
                    if let Some(next) = onsets.range((Excluded(note.start), Unbounded)).next() {
                        note.length = next - note.start;
                    }
                    false
                }
                NoteTool::Staccato { factor } => {
                    let shortened = (f64::from(note.length) * factor).round() as u32;
                    note.length = shortened.max(1);
                    shortened == 0
                }
                NoteTool::SetLength { length } => {
                    note.length = length.min(ticks - note.start);
                    note.length != length
                }
            };
            if clamped {
                report.clamped.push(note.id.clone());
            }
            if *note != before {
                report.changes.push(NoteChange {
                    id: note.id.clone(),
                    before,
                    after: note.clone(),
                });
            }
        }
        Ok(report)
    }
}

impl Document {
    pub(crate) fn preview_note_tool(
        &self,
        pattern: &str,
        notes: &[String],
        tool: NoteTool,
    ) -> Result<Value, String> {
        let audio = self.audio.as_ref().ok_or("document has no beat patterns")?;
        let mut sequence = audio
            .sequence
            .clone()
            .ok_or("document has no beat patterns")?;
        sequence.end.take();
        let report = sequence.apply_note_tool(pattern, notes, tool)?;
        sequence.end(audio.sample_rate)?;
        serde_json::to_value(report).map_err(|error| error.to_string())
    }
}
