use std::path::Path;

use liris::{Analysis, AnalysisOptions, ProjectFile, TimePoint};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "analyze";
const MAX_SOUND_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "behavior":"Measure a mix, a track or a sound file, so that you can judge it without hearing it.",
        "syntax":"liris audio analyze PROJECT|SOUND [--from TIME] [--to TIME] [--track ID] [--bpm N] [--since PROJECT|SOUND] [--full true] [--png OUTPUT.png]",
        "arguments":[argument("source","project-file or WAV, AIFF or FLAC file",true)],
        "options":[
            option("from","seconds, bar:N or bar:N:BEAT",false),
            option("to","seconds, bar:N or bar:N:BEAT",false),
            option("track","audio:ID, beats:N or bus:ID",false),
            option("bpm","beats-per-minute for a sound file",false),
            option("since","earlier project or sound file",false),
            option("full","true|false",false),
            option("png","new-or-existing-png-file",false),
        ],
        "examples":[
            "liris audio analyze song.json --png song.png",
            "liris audio analyze song.json --track beats:3 --from bar:5 --to bar:9",
            "liris audio analyze mix.wav --bpm 120 --since mix-before.wav",
        ],
        "read_only":true,
        "answer":{
            "warnings":"Problems in words. Read these first: clipping, clicks, a cut end, silences, a track that others hide, a written note without a tone, a mix that a phone speaker cannot play, mono loss.",
            "loudness":"Integrated LUFS, loudness range, loudest 3 s and 400 ms, true peak, samples in clipped runs, left/right correlation, level loss in mono.",
            "levels":"One row for each bar, or for each second without a tempo. Long programs join 2, 4 or more. low is below 200 Hz, mid is up to 2 kHz, high is above. Pitches go from strong to weak without overtones. C4 is MIDI key 60, and +14c means 14 cents sharp.",
            "hits":"Starts that can be heard. error_ms compares them with written notes and clips, or with the nearest sixteenth of a sound file with --bpm. off_ms lists errors above 12 ms.",
            "tracks":"Post-fader level of each mixer channel before its bus and the master. hidden_percent counts the rows in which other tracks cover three quarters of its sound.",
            "changes":"With --since: what this sound changes against the earlier one.",
            "full":"Adds octave bands, the loudest track in each band, all hits, up to six pitches, all bars and silences.",
        },
        "levels":"A full-scale sine in both channels is 0 dB.",
        "limits":{"maximum_seconds":liris::ANALYSIS_MAX_SECONDS},
        "png":"Pitch over time with bars, hits and clicks, then the level, then one lane for each track. An existing PNG at that path is replaced.",
    })
}

fn is_project(path: &str) -> Result<bool> {
    use std::io::Read;
    let mut head = [0; 4];
    let count = std::fs::File::open(path)
        .and_then(|mut file| file.read(&mut head))
        .map_err(|error| format!("Cannot read {path}: {error}"))?;
    Ok(!matches!(&head[..count], b"RIFF" | b"FORM" | b"fLaC"))
}

fn measure(path: &str, options: &AnalysisOptions) -> Result<(Analysis, Option<u64>)> {
    if is_project(path)? {
        let snapshot = ProjectFile::new(path)
            .read()
            .map_err(|error| error.to_string())?;
        return Ok((
            snapshot.document.analyze_audio(options)?,
            Some(snapshot.revision),
        ));
    }
    let size = std::fs::metadata(path)
        .map_err(|error| error.to_string())?
        .len();
    if size > MAX_SOUND_BYTES {
        return Err(format!("{path} is larger than 2 GiB"));
    }
    let bytes = std::fs::read(path).map_err(|error| format!("Cannot read {path}: {error}"))?;
    Ok((Analysis::of_sound(&bytes, options)?, None))
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [source, flags @ ..] = args else {
        return Err("Expected liris audio analyze PROJECT|SOUND".into());
    };
    let mut flags = super::midi_import::parse_flags(flags)?;
    let mut time = |name| flags.remove(name).map(TimePoint::parse).transpose();
    let (from, to) = (time("--from")?, time("--to")?);
    let options = AnalysisOptions {
        from,
        to,
        track: flags.remove("--track").map(str::to_owned),
        bpm: flags
            .remove("--bpm")
            .map(|value| crate::finite_number(value, "--bpm"))
            .transpose()?,
    };
    let since = flags.remove("--since");
    let full = match flags.remove("--full") {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => return Err("--full accepts true or false".into()),
    };
    let png = flags.remove("--png");
    if png.is_some_and(|path| !path.to_ascii_lowercase().ends_with(".png")) {
        return Err("--png needs an output path that ends with .png".into());
    }
    if let Some(unknown) = flags.keys().next() {
        return Err(format!(
            "Unknown option {unknown}. Run liris audio describe analyze"
        ));
    }
    let (analysis, revision) = measure(source, &options)?;
    let mut report = analysis.report(full);
    if let Some(revision) = revision {
        report["revision"] = json!(revision);
    }
    if let Some(earlier) = since {
        // An earlier sound file has no tempo, so it uses the bars of the newer one.
        let (before, _) = measure(earlier, &options)?;
        report["changes"] = analysis.changes_since(&before);
    }
    if let Some(path) = png {
        let name = Path::new(source)
            .file_name()
            .map_or(source.as_str().into(), |name| name.to_string_lossy());
        let title = options
            .track
            .as_ref()
            .map_or_else(|| name.to_string(), |track| format!("{name} {track}"));
        std::fs::write(path, analysis.picture(&title)?)
            .map_err(|error| format!("Cannot write {path}: {error}"))?;
        report["png"] = json!(path);
    }
    Ok(Some(report))
}
