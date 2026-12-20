//! Short A/B auditions using the existing verified recording reader.
use super::{EpisodeAudioProcessor, EpisodeAudioReport, EpisodeAudioSettings};
use crate::{
    Document,
    audio::recording_pcm16_wav,
    episode::{EPISODE_SAMPLE_RATE, ResolvedEpisodeClip},
    recordings::{
        RECORDING_PREVIEW_MAX_MS, RecordingRational, RecordingReader, RecordingRoot, RecordingTime,
    },
};

const MAX_SOURCE_SAMPLES: u64 = 16 * EPISODE_SAMPLE_RATE as u64;
const SAMPLES_PER_MS: u64 = EPISODE_SAMPLE_RATE as u64 / 1_000;
const WARM_UP_SAMPLES: u64 = EPISODE_SAMPLE_RATE as u64;

pub struct EpisodeAudioPreview {
    pub first_sample: u64,
    pub sample_count: u32,
    pub dry_wav: Vec<u8>,
    pub processed_wav: Vec<u8>,
    pub report: EpisodeAudioReport,
}

pub fn preview_episode_audio(
    document: &Document,
    root: &RecordingRoot,
    first_sample: u64,
    duration_ms: u32,
    settings: Option<&EpisodeAudioSettings>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<EpisodeAudioPreview, String> {
    if !(1..=RECORDING_PREVIEW_MAX_MS).contains(&duration_ms) {
        return Err(format!(
            "Episode audio preview duration must be 1–{RECORDING_PREVIEW_MAX_MS} ms"
        ));
    }
    let program = document
        .resolve_episode_program()?
        .ok_or("Apply an approved episode before previewing its audio")?;
    if first_sample >= program.sample_count {
        return Err("Episode audio preview starts outside the approved program".into());
    }
    let end = first_sample
        .saturating_add(u64::from(duration_ms) * SAMPLES_PER_MS)
        .min(program.sample_count);
    let warm_start = first_sample.saturating_sub(WARM_UP_SAMPLES);
    let mut frames = vec![[0; 2]; (end - warm_start) as usize];
    let mut budget = MAX_SOURCE_SAMPLES;
    let mut readers = std::collections::BTreeMap::<String, RecordingReader>::new();
    for clip in program
        .clips
        .iter()
        .filter(|clip| clip.start_sample < end && clip.end_sample > warm_start)
    {
        let source = document.recording(&clip.clip.source.recording)?;
        if source.audio.is_none() {
            continue;
        }
        let from = clip.start_sample.max(warm_start);
        let until = clip.end_sample.min(end);
        let reader = match readers.entry(source.id.clone()) {
            std::collections::btree_map::Entry::Occupied(reader) => reader.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                if cancelled() {
                    return Err("Episode audio preview cancelled".into());
                }
                entry.insert(root.preview_reader(source)?)
            }
        };
        read_clip(
            reader,
            clip,
            from,
            &mut frames[(from - warm_start) as usize..(until - warm_start) as usize],
            &mut budget,
            cancelled,
        )?;
    }
    let settings = settings
        .or_else(|| document.episode_audio())
        .cloned()
        .unwrap_or_default();
    let mut processor = EpisodeAudioProcessor::new(document, &program, &settings, warm_start)?;
    let warm_count = (first_sample - warm_start) as usize;
    let (warmup, audition) = frames.split_at_mut(warm_count);
    let dry_wav = wav(audition)?;
    processor.mix(warm_start, warmup)?;
    processor.meter = super::meter::Meter::default();
    processor.original_full_scale_samples = 0;
    processor.mix(first_sample, audition)?;
    Ok(EpisodeAudioPreview {
        first_sample,
        sample_count: audition.len() as u32,
        dry_wav,
        processed_wav: wav(audition)?,
        report: processor.report(),
    })
}

fn read_clip(
    reader: &mut RecordingReader,
    clip: &ResolvedEpisodeClip,
    from: u64,
    output: &mut [[i16; 2]],
    budget: &mut u64,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let speed = clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    });
    let denominator = u128::from(speed.denominator);
    let numerator = u128::from(speed.numerator);
    let source_sample =
        |time_us: u64| (u128::from(time_us) * u128::from(EPISODE_SAMPLE_RATE)).div_ceil(1_000_000);
    let anchor = source_sample(clip.clip.source.start_us);
    let source_end = source_sample(clip.clip.source.end_us);
    let offset = u128::from(from - clip.start_sample);
    let first = (anchor + offset * numerator / denominator).min(source_end);
    let end = (anchor + ((offset + output.len() as u128) * numerator).div_ceil(denominator) + 1)
        .min(source_end);
    let count =
        u64::try_from(end - first).map_err(|_| "Episode audio range exceeds its preview budget")?;
    *budget = budget
        .checked_sub(count)
        .ok_or("Choose a shorter audition for this retimed interval")?;
    let samples = read_source(reader, first as u64, count, cancelled)?;
    for (index, target) in output.iter_mut().enumerate() {
        let position = (offset + index as u128) * numerator;
        let integer = anchor + position / denominator;
        if integer >= source_end {
            break;
        }
        let sample = (integer - first) as usize;
        let a = samples.get(sample).copied().unwrap_or([0; 2]);
        let blend = (position % denominator) as f64 / f64::from(speed.denominator);
        if blend == 0.0 {
            *target = a;
        } else {
            let b = samples.get(sample + 1).copied().unwrap_or([0; 2]);
            for channel in 0..2 {
                target[channel] = ((f64::from(b[channel]) - f64::from(a[channel])) * blend
                    + f64::from(a[channel]))
                .round() as i16;
            }
        }
    }
    Ok(())
}

fn read_source(
    reader: &mut RecordingReader,
    first: u64,
    count: u64,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<[i16; 2]>, String> {
    let mut decoded = Vec::with_capacity(count as usize);
    while (decoded.len() as u64) < count {
        let consumed = decoded.len() as u64;
        let remaining = count - consumed;
        let duration = remaining
            .div_ceil(SAMPLES_PER_MS)
            .min(u64::from(RECORDING_PREVIEW_MAX_MS));
        let time = RecordingTime::new(first + consumed, EPISODE_SAMPLE_RATE)?;
        let Some(sound) = reader.sound_at(time, duration as u32, cancelled)? else {
            break;
        };
        let frames = sound.pcm16_stereo()?;
        let take = frames.len().min(remaining as usize);
        if take == 0 {
            break;
        }
        decoded.extend_from_slice(&frames[..take]);
    }
    Ok(decoded)
}

fn wav(frames: &[[i16; 2]]) -> Result<Vec<u8>, String> {
    let pcm = frames
        .iter()
        .flatten()
        .flat_map(|sample| sample.to_le_bytes())
        .collect::<Vec<_>>();
    recording_pcm16_wav(EPISODE_SAMPLE_RATE, 2, frames.len() as u32, &pcm)
}
