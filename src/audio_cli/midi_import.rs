use std::collections::BTreeMap;

use liris::{MIDI_IMPORT_MAX_BYTES, MidiImport, MidiSplitMode, ProjectEdit};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const MIME: &str = "audio/midi";

pub(crate) fn split_mode(value: &str) -> Result<MidiSplitMode> {
    match value {
        "track" => Ok(MidiSplitMode::Track),
        "channel" => Ok(MidiSplitMode::Channel),
        "single" => Ok(MidiSplitMode::Single),
        _ => Err("MIDI split must be track, channel, or single".into()),
    }
}

pub(super) fn parse_flags(flags: &[String]) -> Result<BTreeMap<&str, &str>> {
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each MIDI or audio input option".into());
    }
    let mut options = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Duplicate option {}", pair[0]));
        }
    }
    Ok(options)
}

pub(super) fn extract_split(options: &mut BTreeMap<&str, &str>) -> Result<MidiSplitMode> {
    options
        .remove("--split")
        .map(split_mode)
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(crate) fn info(args: &[String]) -> Result<Value> {
    let [source, flags @ ..] = args else {
        return Err(
            "Expected liris audio midi-info SOURCE.mid|- [--split track|channel|single]".into(),
        );
    };
    let mut options = parse_flags(flags)?;
    let split = extract_split(&mut options)?;
    if !options.is_empty() {
        return Err("midi-info accepts only --split".into());
    }
    let bytes = super::read_input(source, MIDI_IMPORT_MAX_BYTES, false)?;
    let import = MidiImport::new(&bytes, split)?;
    serde_json::to_value(import.summary()).map_err(|error| error.to_string())
}

pub(crate) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err("Expected liris audio place-midi PROJECT ID SOURCE.mid|- --start TICK".into());
    };
    let mut options = parse_flags(flags)?;
    let split = extract_split(&mut options)?;
    let start = tick(
        options
            .remove("--start")
            .ok_or("MIDI placement requires --start TICK")?,
    )?;
    if !options.is_empty() {
        return Err("place-midi accepts --start and --split".into());
    }
    let bytes = super::read_input(source, MIDI_IMPORT_MAX_BYTES, false)?;
    ProjectEdit::place_midi(&bytes, id, start, split).map_err(|error| error.to_string())
}

pub(crate) fn tick(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| "Expected a nonnegative integer tick".into())
}

pub(crate) fn help() -> Value {
    json!({
        "media_type":MIME,
        "maximum_input_bytes":MIDI_IMPORT_MAX_BYTES,
        "default_split":"track",
        "split_modes":["track","channel","single"],
        "ticks_per_quarter":liris::SEQUENCE_TICKS_PER_QUARTER,
        "scope":"Imports Standard MIDI type 0 or 1 with PPQ timing and bounded stepped tempo into editable patterns. Preview reports the initial tempo, tempo point count, note count, split groups, pattern count and warnings. SMPTE timing is unsupported. Some controller, pitch bend and system-exclusive messages are ignored with warnings.",
        "placement":"Places patterns in a single edit. The ID prefixes the new pattern and placement IDs. Existing sequencer tempo points and swing are preserved. Imported tempo points apply only when there is no existing sequencer. An unplaced first pattern keeps playing at tick zero.",
        "preview_fields":["format","ppq","bpm","tempo_points","notes","groups","patterns","duration_ticks","group_summaries","warnings"],
        "routes":{
            "import":"POST /import-midi[?split=track|channel|single]",
            "place":"POST [PROJECT_PREFIX]/place-midi?id=ID&revision=N&start=TICK[&split=track|channel|single]",
            "info":"POST /midi-info[?split=track|channel|single]"
        }
    })
}
