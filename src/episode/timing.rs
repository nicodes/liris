use super::*;

const MICROS: u128 = 1_000_000;
const INVALID_TIMING: &str = "Episode timing exceeds the supported rational range";

#[derive(Clone, Copy)]
struct Time {
    numerator: u128,
    denominator: u128,
}

impl Time {
    const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };

    fn new(numerator: u128, denominator: u128) -> Self {
        let divisor = gcd(numerator, denominator);
        Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        }
    }

    fn clip(clip: &EpisodeClip) -> Result<Self, String> {
        let speed = clip.speed.unwrap_or(RecordingRational {
            numerator: 1,
            denominator: 1,
        });
        if speed.numerator == 0
            || speed.denominator == 0
            || clip.source.end_us <= clip.source.start_us
        {
            return Err(INVALID_TIMING.into());
        }
        Ok(Self::new(
            u128::from(clip.source.end_us - clip.source.start_us) * u128::from(speed.denominator),
            u128::from(speed.numerator),
        ))
    }

    fn add(self, other: Self) -> Result<Self, String> {
        let shared = gcd(self.denominator, other.denominator);
        let left = other.denominator / shared;
        let right = self.denominator / shared;
        let a = self.numerator.checked_mul(left).ok_or(INVALID_TIMING)?;
        let b = other.numerator.checked_mul(right).ok_or(INVALID_TIMING)?;
        let sum = a.checked_add(b).ok_or(INVALID_TIMING)?;
        let denominator = self.denominator.checked_mul(left).ok_or(INVALID_TIMING)?;
        Ok(Self::new(sum, denominator))
    }

    fn rounded(self, numerator: u128, denominator: u128) -> Result<u64, String> {
        let a = gcd(self.numerator, denominator);
        let b = gcd(self.denominator, numerator);
        let numerator = (self.numerator / a)
            .checked_mul(numerator / b)
            .ok_or(INVALID_TIMING)?;
        let denominator = (self.denominator / b)
            .checked_mul(denominator / a)
            .ok_or(INVALID_TIMING)?;
        let whole = numerator / denominator;
        let rounded = whole + u128::from(numerator % denominator >= denominator.div_ceil(2));
        u64::try_from(rounded).map_err(|_| INVALID_TIMING.into())
    }
}

pub(super) fn resolve<'a>(
    brief: &EpisodeBrief,
    clips: impl Iterator<Item = &'a EpisodeClip>,
    clock: RecordingRational,
    sources: &[RecordingSource],
) -> Result<EpisodeResolution, String> {
    if clock.numerator == 0 || clock.denominator == 0 {
        return Err("Invalid episode frame clock".into());
    }
    let clips: Vec<_> = clips.collect();
    let (kept, omitted, uncovered_protected) = coverage(brief, clips.iter().copied(), sources);
    let mut time = Time::ZERO;
    let mut frame_count = 0;
    let mut sample_count = 0;
    let mut incoming = 0;
    let mut resolved = Vec::with_capacity(clips.len());
    for (i, &clip) in clips.iter().enumerate() {
        let duration = Time::clip(clip)?;
        let (outgoing, next_incoming) = match clip.transition {
            EpisodeTransition::Cut => (0, 0),
            EpisodeTransition::DipToBlack { duration_us } if i + 1 == clips.len() => {
                (duration_us, 0)
            }
            EpisodeTransition::DipToBlack { duration_us } => {
                (duration_us.div_ceil(2), duration_us / 2)
            }
        };
        if u128::from(incoming) + u128::from(outgoing) > duration.numerator / duration.denominator {
            return Err(format!(
                "Transitions exceed the duration of episode clip {:?}",
                clip.id
            ));
        }
        incoming = next_incoming;
        time = time.add(duration)?;
        let end_frame = time.rounded(
            u128::from(clock.numerator),
            MICROS * u128::from(clock.denominator),
        )?;
        if end_frame > u64::from(crate::timeline::MAX_TIMELINE_FRAMES) {
            return Err("Episode exceeds the maximum project timeline length".into());
        }
        let end_frame = end_frame as u32;
        let end_sample = time.rounded(u128::from(EPISODE_SAMPLE_RATE), MICROS)?;
        if end_frame <= frame_count {
            return Err(format!(
                "Episode clip {:?} must occupy at least one output frame",
                clip.id
            ));
        }
        resolved.push(ResolvedEpisodeClip {
            clip: clip.clone(),
            start_frame: frame_count,
            end_frame,
            start_sample: sample_count,
            end_sample,
        });
        frame_count = end_frame;
        sample_count = end_sample;
    }
    Ok(EpisodeResolution {
        brief: brief.clone(),
        clock,
        duration_us: time.rounded(1, 1)?,
        frame_count,
        sample_count,
        clips: resolved,
        kept,
        omitted,
        uncovered_protected,
    })
}

pub(super) fn coverage<'a>(
    brief: &EpisodeBrief,
    clips: impl Iterator<Item = &'a EpisodeClip>,
    sources: &[RecordingSource],
) -> (Vec<SourceRange>, Vec<SourceRange>, Vec<String>) {
    let clips: Vec<_> = clips.collect();
    let mut kept = Vec::new();
    let mut omitted = Vec::new();
    for source in sources {
        let range = |start_us, end_us| SourceRange {
            recording: source.id.clone(),
            start_us,
            end_us,
        };
        let mut selected: Vec<_> = clips
            .iter()
            .filter(|clip| clip.source.recording == source.id)
            .map(|clip| (clip.source.start_us, clip.source.end_us))
            .collect();
        selected.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (start, end) in selected {
            if let Some(last) = merged.last_mut().filter(|last| start <= last.1) {
                last.1 = last.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        let mut cursor = 0;
        for (start, end) in merged {
            if cursor < start {
                omitted.push(range(cursor, start));
            }
            kept.push(range(start, end));
            cursor = end;
        }
        if cursor < source.duration_us {
            omitted.push(range(cursor, source.duration_us));
        }
    }
    let uncovered = brief
        .protected
        .iter()
        .filter(|protected| {
            let target = &protected.source;
            !kept.iter().any(|range| {
                range.recording == target.recording
                    && range.start_us <= target.start_us
                    && range.end_us >= target.end_us
            })
        })
        .map(|protected| protected.id.clone())
        .collect();
    (kept, omitted, uncovered)
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
