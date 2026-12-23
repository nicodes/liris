use std::{collections::BTreeMap, io::Write, path::Path};

use liris::{
    MIDI_MAX_BYTES, MidiDrums, MidiOptions, MidiSplit, MidiTiming, STEMS_MAX_BYTES,
    STEMS_MAX_WAV_BYTES, Snapshot, StemsGroup, StemsOptions, WavDepth,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

#[derive(Clone, Copy)]
pub(crate) enum Format {
    Midi,
    Stems,
}

pub(crate) enum Options<'a> {
    Midi(MidiOptions<'a>),
    Stems(StemsOptions),
}

impl Format {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Midi => ".mid",
            Self::Stems => "-stems.zip",
        }
    }

    pub(crate) fn media_type(self) -> &'static str {
        match self {
            Self::Midi => "audio/midi",
            Self::Stems => "application/zip",
        }
    }

    pub(crate) fn help(self) -> Value {
        match self {
            Self::Midi => json!({
                "route":"GET [PROJECT_PREFIX]/export.mid?revision=N[&pattern=ID][&timing=played|written][&split=voice|single][&drums=gm|authored]",
                "maximum_bytes":MIDI_MAX_BYTES,
                "scope":"Exports the active playlist. Legacy projects without saved arrangements or placements use the first pattern. An empty saved arrangement exports no notes. Select --pattern to export just that pattern. MIDI carries note events and stepped tempo. Audio clips, embedded samples, synth settings and one-shot tails require rendered audio or a native project.",
                "defaults":{"timing":"played","split":"voice","drums":"gm"},
                "timing":"Played includes swing. Written uses the authored note ticks.",
                "split":"Voice writes a type 1 file. Single writes a type 0 file.",
                "drums":"GM maps drum voices to General MIDI percussion. Authored keeps their saved note numbers.",
                "overlap":"Every note-on and note-off is preserved. Receivers may pair overlapping notes of the same pitch and channel differently."
            }),
            Self::Stems => json!({
                "route":"GET [PROJECT_PREFIX]/stems.zip?revision=N[&group=voice|track][&bit_depth=16|24|32f][&start=N][&end=N]",
                "maximum_bytes":STEMS_MAX_BYTES,
                "maximum_aggregate_wav_bytes":STEMS_MAX_WAV_BYTES,
                "scope":"Exports a ZIP with manifest.json and aligned stereo WAV stems per voice or playlist track, plus one per audio clip. Muted material is silent. The range uses inclusive start and exclusive end sample frames.",
                "defaults":{"group":"voice","bit_depth":"32f","start":0,"end":"full mix duration"}
            }),
        }
    }

    pub(crate) fn describe(self) -> (Vec<Value>, Vec<Value>, &'static str, String) {
        match self {
            Self::Midi => (
                vec![argument("output", "mid-file-or-stdout", true)],
                vec![
                    option("pattern", "pattern-id", false),
                    option("timing", "played|written", false),
                    option("split", "voice|single", false),
                    option("drums", "gm|authored", false),
                ],
                "OUTPUT.mid|OUTPUT.midi|- [--pattern ID] [--timing played|written] [--split voice|single] [--drums gm|authored]",
                "song.json notes.mid --timing written".into(),
            ),
            Self::Stems => (
                vec![argument("output", "zip-file-or-stdout", true)],
                vec![
                    option("group", "voice|track", false),
                    option("bit-depth", "16|24|32f", false),
                    option("start", "sample-frame", false),
                    option("end", "sample-frame", false),
                    option("loudness", "integrated LUFS of the complete mix", false),
                    option(
                        "true-peak",
                        "true-peak ceiling of the complete mix in dB",
                        false,
                    ),
                ],
                "OUTPUT.zip|- [--group voice|track] [--bit-depth 16|24|32f] [--start N] [--end N] [--loudness LUFS] [--true-peak DB]",
                "song.json stems.zip --group track".into(),
            ),
        }
    }

    pub(crate) fn options<'a>(self, fields: BTreeMap<&str, &'a str>) -> Result<Options<'a>> {
        match self {
            Self::Midi => {
                let mut options = MidiOptions::default();
                for (key, value) in fields {
                    match (key, value) {
                        ("pattern", id) if !id.is_empty() => options.pattern = Some(id),
                        ("timing", "played") => options.timing = MidiTiming::Played,
                        ("timing", "written") => options.timing = MidiTiming::Written,
                        ("split", "voice") => options.split = MidiSplit::Voice,
                        ("split", "single") => options.split = MidiSplit::Single,
                        ("drums", "gm") => options.drums = MidiDrums::Gm,
                        ("drums", "authored") => options.drums = MidiDrums::Authored,
                        _ => return Err(format!("Invalid MIDI option or value for {key}")),
                    }
                }
                Ok(Options::Midi(options))
            }
            Self::Stems => {
                let mut options = StemsOptions::default();
                for (key, value) in fields {
                    match (key, value) {
                        ("group", "voice") => options.group = StemsGroup::Voice,
                        ("group", "track") => options.group = StemsGroup::Track,
                        ("bit_depth", depth) => options.depth = WavDepth::parse(depth)?,
                        ("start", start) => options.start = Some(super::sample_frame(start)?),
                        ("end", end) => options.end = Some(super::sample_frame(end)?),
                        ("loudness", value) => {
                            options.target.lufs = Some(crate::finite_number(value, "--loudness")?);
                        }
                        ("true-peak", value) => {
                            options.target.true_peak_db =
                                Some(crate::finite_number(value, "--true-peak")?);
                        }
                        _ => return Err(format!("Invalid stems option or value for {key}")),
                    }
                }
                Ok(Options::Stems(options))
            }
        }
    }

    pub(crate) fn export(self, snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
        let [output, flags @ ..] = args else {
            return Err("Provide an output path or - for stdout".into());
        };
        if !flags.len().is_multiple_of(2) {
            return Err("Provide a value for each audio export option".into());
        }
        let mut fields = BTreeMap::new();
        for pair in flags.chunks_exact(2) {
            let key = pair[0].strip_prefix("--").unwrap_or_default();
            let key = if key == "bit-depth" { "bit_depth" } else { key };
            if pair[0] == "--bit_depth" || fields.insert(key, pair[1].as_str()).is_some() {
                return Err(format!("Invalid or repeated export option {}", pair[0]));
            }
        }
        let options = self.options(fields)?;
        if output == "-" {
            let bytes = options.render(snapshot, || false)?;
            std::io::stdout()
                .lock()
                .write_all(&bytes)
                .map_err(|error| error.to_string())?;
            return Ok(None);
        }
        let path = Path::new(output);
        let extensions: &[&str] = match self {
            Self::Midi => &["mid", "midi"],
            Self::Stems => &["zip"],
        };
        if !path.extension().is_some_and(|ext| {
            extensions
                .iter()
                .any(|expected| ext.eq_ignore_ascii_case(expected))
        }) {
            return Err(format!(
                "Expected a .{} output path",
                extensions.join(" or .")
            ));
        }
        let (bytes, format) = match options {
            Options::Midi(options) => (snapshot.write_midi(path, options), "midi"),
            Options::Stems(options) => (snapshot.write_stems(path, options), "stems"),
        };
        let mut report = json!({
            "revision":snapshot.revision,"output":output,
            "bytes":bytes.map_err(|error| error.to_string())?,"format":format
        });
        if matches!(self, Self::Midi) {
            let warnings = snapshot.document.midi_export_warnings();
            if !warnings.is_empty() {
                report["warnings"] = json!(warnings);
            }
        }
        Ok(Some(report))
    }
}

impl Options<'_> {
    pub(crate) fn render(
        self,
        snapshot: &Snapshot,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>> {
        match self {
            Self::Midi(options) => snapshot
                .document
                .export_midi_cancellable(options, cancelled),
            Self::Stems(options) => snapshot
                .document
                .export_stems_cancellable(options, cancelled),
        }
    }
}
