use std::fmt::Write;

use serde::{Deserialize, Serialize};

use super::{Cue, MAX_CAPTION_BYTES, MAX_CAPTION_CUES, validate_text};
use crate::timeline::frame_sample;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionFormat {
    Srt,
    Vtt,
}

impl CaptionFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "srt" => Ok(Self::Srt),
            "vtt" => Ok(Self::Vtt),
            _ => Err("caption format requires srt or vtt".into()),
        }
    }
}

pub(super) fn parse(format: CaptionFormat, source: &str, fps: f64) -> Result<Vec<Cue>, String> {
    if source.len() > MAX_CAPTION_BYTES {
        return Err(format!("caption sidecar exceeds {MAX_CAPTION_BYTES} bytes"));
    }
    let source = source
        .strip_prefix('\u{feff}')
        .unwrap_or(source)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut lines = source.lines().peekable();
    if format == CaptionFormat::Vtt {
        let header = lines.next().ok_or("expected a WEBVTT header")?;
        if !(header == "WEBVTT" || header.starts_with("WEBVTT ") || header.starts_with("WEBVTT\t"))
        {
            return Err("expected a WEBVTT header".into());
        }
        if lines.peek().is_some_and(|line| !line.trim().is_empty()) {
            return Err(
                "WebVTT header metadata is unsupported; use a blank line after WEBVTT".into(),
            );
        }
    }
    let mut cues = Vec::new();
    while let Some(first) = lines.find(|line| !line.trim().is_empty()) {
        if format == CaptionFormat::Vtt
            && (first == "NOTE" || first.starts_with("NOTE ") || first.starts_with("NOTE\t"))
        {
            for _ in lines.by_ref().take_while(|line| !line.trim().is_empty()) {}
            continue;
        }
        if format == CaptionFormat::Vtt && matches!(first, "STYLE" | "REGION") {
            return Err("WebVTT STYLE and REGION blocks are unsupported".into());
        }
        let index = cues.len() + 1;
        if index > MAX_CAPTION_CUES {
            return Err(format!("caption sidecar exceeds {MAX_CAPTION_CUES} cues"));
        }
        let timing = if first.contains("-->") {
            first
        } else {
            if format == CaptionFormat::Srt && !first.bytes().all(|c| c.is_ascii_digit()) {
                return Err(format!(
                    "SRT cue {index} requires a numeric index or a timing line"
                ));
            }
            lines
                .next()
                .ok_or_else(|| format!("cue {index} is missing a timing line"))?
        };
        let (start_ms, end_ms) =
            time_range(timing, format).map_err(|error| format!("cue {index}: {error}"))?;
        let start = (start_ms as f64 * fps / 1_000.0).round() as u32;
        let end = ((end_ms as f64 * fps / 1_000.0).round() as u32).max(start.saturating_add(1));
        let mut text = String::new();
        for line in lines.by_ref().take_while(|line| !line.trim().is_empty()) {
            if !text.is_empty() {
                text.push('\n');
            }
            plain_text(line, &mut text).map_err(|error| format!("cue {index}: {error}"))?;
        }
        validate_text(&text).map_err(|error| format!("cue {index}: {error}"))?;
        cues.push(Cue {
            id: format!("cue-{index}"),
            start,
            end,
            text,
        });
    }
    if cues.is_empty() {
        return Err("caption sidecar contains no cues".into());
    }
    Ok(cues)
}

fn time_range(line: &str, format: CaptionFormat) -> Result<(u64, u64), String> {
    let (left, right) = line
        .split_once("-->")
        .ok_or("expected a timestamp range separated by -->")?;
    let start = timestamp(left.trim(), format)?;
    let mut right = right.split_ascii_whitespace();
    let end = timestamp(right.next().ok_or("missing end timestamp")?, format)?;
    if right.next().is_some() {
        return Err("cue positioning and other timing-line settings are unsupported".into());
    }
    if start >= end {
        return Err("end time must follow start time".into());
    }
    Ok((start, end))
}

fn timestamp(raw: &str, format: CaptionFormat) -> Result<u64, String> {
    let separator = if format == CaptionFormat::Srt {
        ','
    } else {
        '.'
    };
    let invalid = || format!("invalid {format:?} timestamp {raw:?}");
    let (time, fraction) = raw.split_once(separator).ok_or_else(invalid)?;
    if fraction.len() != 3 || !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    let part = |field: &str, width: usize| {
        (field.len() == width && field.bytes().all(|c| c.is_ascii_digit()))
            .then(|| field.parse::<u64>().ok())
            .flatten()
            .ok_or_else(invalid)
    };
    let mut fields = time.rsplit(':');
    let seconds = part(fields.next().ok_or_else(invalid)?, 2)?;
    let minutes = part(fields.next().ok_or_else(invalid)?, 2)?;
    let hours = match fields.next() {
        Some(value) if (2..=4).contains(&value.len()) => part(value, value.len())?,
        None if format == CaptionFormat::Vtt => 0,
        _ => return Err(invalid()),
    };
    if seconds >= 60 || minutes >= 60 || fields.next().is_some() {
        return Err(invalid());
    }
    Ok(((hours * 60 + minutes) * 60 + seconds) * 1_000 + part(fraction, 3)?)
}

fn plain_text(line: &str, result: &mut String) -> Result<(), &'static str> {
    if line.contains('<') || line.contains("{\\") {
        return Err(
            "subtitle formatting tags are unsupported; use plain text or &lt; for a literal <",
        );
    }
    let mut rest = line;
    while let Some((leading, suffix)) = rest.split_once('&') {
        result.push_str(leading);
        if let Some((entity, character)) = [
            ("amp;", '&'),
            ("lt;", '<'),
            ("gt;", '>'),
            ("nbsp;", '\u{a0}'),
            ("lrm;", '\u{200e}'),
            ("rlm;", '\u{200f}'),
            ("quot;", '"'),
            ("apos;", '\''),
        ]
        .into_iter()
        .find(|(entity, _)| suffix.starts_with(entity))
        {
            result.push(character);
            rest = &suffix[entity.len()..];
        } else {
            result.push('&');
            rest = suffix;
        }
    }
    result.push_str(rest);
    Ok(())
}

pub(super) fn write(format: CaptionFormat, cues: &[Cue], fps: f64) -> Result<String, String> {
    write_times(
        format,
        cues.iter().map(|cue| {
            let to_ms = |frame| frame_sample(i64::from(frame), 1000, fps).round() as u64;
            (to_ms(cue.start), to_ms(cue.end), cue.text.as_str())
        }),
    )
}

pub(crate) fn write_times<'a>(
    format: CaptionFormat,
    cues: impl IntoIterator<Item = (u64, u64, &'a str)>,
) -> Result<String, String> {
    let mut output = String::new();
    if format == CaptionFormat::Vtt {
        output.push_str("WEBVTT\n\n");
    }
    for (index, (start, end, text)) in cues.into_iter().enumerate() {
        if format == CaptionFormat::Srt {
            writeln!(output, "{}", index + 1).unwrap();
        }
        write_time(&mut output, start, format);
        output.push_str(" --> ");
        write_time(&mut output, end, format);
        output.push('\n');
        for character in text.chars() {
            match character {
                '&' => output.push_str("&amp;"),
                '<' => output.push_str("&lt;"),
                '>' => output.push_str("&gt;"),
                _ => output.push(character),
            }
        }
        output.push_str("\n\n");
        if output.len() > MAX_CAPTION_BYTES {
            return Err(format!("caption sidecar exceeds {MAX_CAPTION_BYTES} bytes"));
        }
    }
    Ok(output)
}

fn write_time(output: &mut String, ms: u64, format: CaptionFormat) {
    let separator = if format == CaptionFormat::Srt {
        ','
    } else {
        '.'
    };
    write!(
        output,
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60,
        ms % 1_000
    )
    .unwrap();
}
