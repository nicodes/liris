use std::collections::BTreeSet;

use super::{NoteChange, NoteTool, Pattern, SEQUENCE_MAX_NOTES, ToolReport};

pub(super) fn edit(
    pattern: &mut Pattern,
    indexes: Vec<usize>,
    tool: NoteTool,
    available: usize,
    report: &mut ToolReport,
) -> Result<(), String> {
    if matches!(tool, NoteTool::Glue) {
        glue(pattern, indexes, report);
        return Ok(());
    }
    if let NoteTool::Slice { tick } = tool
        && tick > pattern.ticks()
    {
        return Err("Slice tick is outside the pattern".into());
    }
    let mut used: BTreeSet<String> = pattern.notes.iter().map(|note| note.id.clone()).collect();
    let mut next_id = (1..).map(|ordinal| format!("cut-{ordinal}"));
    let mut changed = Vec::new();
    for index in indexes {
        let before = &pattern.notes[index];
        let end = before.start + before.length;
        let (grid, gate) = match tool {
            NoteTool::Slice { tick } if before.start < tick && tick < end => {
                (tick - before.start, 1.0)
            }
            NoteTool::Chop { grid, gate } if grid < before.length => (grid, gate),
            _ => {
                report.unchanged.push(before.id.clone());
                continue;
            }
        };
        let mut after = before.clone();
        after.length = gated_length(grid, gate);
        if after != *before {
            changed.push(index);
            report.changes.push(NoteChange {
                id: after.id.clone(),
                before: before.clone(),
                after,
            });
        }
        let slice = matches!(tool, NoteTool::Slice { .. });
        let mut start = before.start + grid;
        while start < end {
            if report.added.len() == available {
                return Err(format!(
                    "Note edit exceeds the {SEQUENCE_MAX_NOTES} note limit"
                ));
            }
            let mut added = before.clone();
            added.id = next_id
                .find(|id| used.insert(id.clone()))
                .expect("bounded note IDs");
            added.start = start;
            let block = if slice {
                end - start
            } else {
                grid.min(end - start)
            };
            added.length = gated_length(block, gate);
            report.added.push(added);
            start += block;
        }
    }
    // Apply only after planning the entire change and checking the note limit.
    for (index, change) in changed.into_iter().zip(&report.changes) {
        pattern.notes[index] = change.after.clone();
    }
    pattern.notes.extend(report.added.iter().cloned());
    Ok(())
}

fn gated_length(block: u32, gate: f64) -> u32 {
    (f64::from(block) * gate).round().max(1.0) as u32
}

fn glue(pattern: &mut Pattern, mut indexes: Vec<usize>, report: &mut ToolReport) {
    indexes.sort_unstable_by_key(|&index| {
        let note = &pattern.notes[index];
        (note.key, note.start, index)
    });
    let mut removed = BTreeSet::new();
    let mut groups = indexes.into_iter().peekable();
    while let Some(index) = groups.next() {
        let first = &pattern.notes[index];
        let mut end = first.start + first.length;
        let mut count = 1;
        while let Some(&next) = groups.peek() {
            let note = &pattern.notes[next];
            if note.key != first.key || note.start > end {
                break;
            }
            end = end.max(note.start + note.length);
            report.removed.push(note.clone());
            removed.insert(note.id.clone());
            groups.next();
            count += 1;
        }
        if count == 1 {
            report.unchanged.push(first.id.clone());
        } else {
            let mut after = first.clone();
            after.length = end - first.start;
            report.changes.push(NoteChange {
                id: first.id.clone(),
                before: first.clone(),
                after: after.clone(),
            });
            pattern.notes[index] = after;
        }
    }
    pattern.notes.retain(|note| !removed.contains(&note.id));
}
