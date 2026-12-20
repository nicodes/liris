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
            EpisodeTransition::Cut | EpisodeTransition::CrossDissolve { .. } => (0, 0),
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
        let item = ResolvedEpisodeClip {
            clip: clip.clone(),
            start_frame: frame_count,
            end_frame,
            start_sample: sample_count,
            end_sample,
        };
        if let Some(hold) = clip.picture_hold {
            hold.validate(end_frame - frame_count)?;
            protect_picture_hold(&item, hold, clock, &brief.protected)?;
        }
        resolved.push(item);
        frame_count = end_frame;
        sample_count = end_sample;
    }
    let dissolves = resolve_dissolves(&resolved, clock, sources)?;
    Ok(EpisodeResolution {
        brief: brief.clone(),
        clock,
        duration_us: time.rounded(1, 1)?,
        frame_count,
        sample_count,
        clips: resolved,
        dissolves,
        kept,
        omitted,
        uncovered_protected,
    })
}

pub(super) fn audio_output_us(clip: &ResolvedEpisodeClip, source_us: u64) -> u64 {
    let speed = clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    });
    let src_offset = u128::from(source_us - clip.clip.source.start_us);
    let start = u128::from(clip.start_sample) * 1_000_000 * u128::from(speed.numerator);
    let offset = src_offset * u128::from(speed.denominator) * u128::from(EPISODE_SAMPLE_RATE);
    ((start + offset) / (u128::from(speed.numerator) * u128::from(EPISODE_SAMPLE_RATE))) as u64
}

pub(crate) fn picture_source_phase(
    clip: &ResolvedEpisodeClip,
    clock: RecordingRational,
    frame: u32,
    origin_us: i64,
) -> Result<(i128, i128), String> {
    let speed = clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    });
    let base = i128::from(clock.numerator) * i128::from(speed.denominator);
    let offset = (i128::from(frame) - i128::from(clip.start_frame))
        * MICROS as i128
        * i128::from(clock.denominator)
        * i128::from(speed.numerator);
    let target = (i128::from(origin_us) + i128::from(clip.clip.source.start_us))
        .checked_mul(base)
        .and_then(|value| value.checked_add(offset))
        .ok_or(INVALID_TIMING)?;
    Ok((target, base))
}

fn protect_picture_hold(
    clip: &ResolvedEpisodeClip,
    hold: EpisodePictureHold,
    clock: RecordingRational,
    protected: &[ProtectedMoment],
) -> Result<(), String> {
    // The anchor's own output frame remains its original picture. Check the
    // two other intervals on the exact source clock used by picture playback.
    let changed = [
        hold.start_frame..hold.end_frame.min(hold.picture_frame),
        hold.start_frame.max(hold.picture_frame + 1)..hold.end_frame,
    ];
    for range in changed.into_iter().filter(|range| !range.is_empty()) {
        let (start, base) = picture_source_phase(clip, clock, clip.start_frame + range.start, 0)?;
        let (end, _) = picture_source_phase(clip, clock, clip.start_frame + range.end, 0)?;
        let end = end.min(i128::from(clip.clip.source.end_us) * base);
        if let Some(moment) = protected.iter().find(|moment| {
            moment.source.recording == clip.clip.source.recording
                && start.max(i128::from(moment.source.start_us) * base)
                    < end.min(i128::from(moment.source.end_us) * base)
        }) {
            return Err(format!(
                "The picture hold would replace video during protected moment {:?}. Choose a hold interval outside it.",
                moment.id
            ));
        }
    }
    Ok(())
}

fn resolve_dissolves(
    clips: &[ResolvedEpisodeClip],
    clock: RecordingRational,
    sources: &[RecordingSource],
) -> Result<Vec<ResolvedEpisodeDissolve>, String> {
    let mut result: Vec<ResolvedEpisodeDissolve> = Vec::new();
    for (index, left) in clips.iter().enumerate() {
        let EpisodeTransition::CrossDissolve { to, frames, blend } = &left.clip.transition else {
            continue;
        };
        let right = clips
            .get(index + 1)
            .filter(|clip| clip.clip.id == *to)
            .ok_or_else(|| {
                format!(
                    "Dissolve from {:?} requires {:?} as its next included shot",
                    left.clip.id, to
                )
            })?;
        if left.clip.picture_hold.is_some() || right.clip.picture_hold.is_some() {
            return Err("Clear a picture hold before using its shot in a centered dissolve".into());
        }
        let cut = left.end_frame;
        let start = cut
            .checked_sub(frames / 2)
            .filter(|start| *start >= left.start_frame)
            .ok_or("Dissolve exceeds its outgoing shot")?;
        let end = cut
            .checked_add(frames / 2)
            .filter(|end| *end <= right.end_frame)
            .ok_or("Dissolve exceeds its incoming shot")?;
        if result.last().is_some_and(|prior| prior.end_frame > start) {
            return Err("Centered dissolves cannot overlap".into());
        }
        let left_dip = index
            .checked_sub(1)
            .and_then(|i| clips.get(i))
            .map_or(0, |prior| {
                if let EpisodeTransition::DipToBlack { duration_us } = prior.clip.transition {
                    duration_us / 2
                } else {
                    0
                }
            });
        let right_dip = if let EpisodeTransition::DipToBlack { duration_us } = right.clip.transition
        {
            if index + 2 == clips.len() {
                duration_us
            } else {
                duration_us.div_ceil(2)
            }
        } else {
            0
        };
        let elapsed = |frames: u32| u128::from(frames) * MICROS * u128::from(clock.denominator);
        if elapsed(start - left.start_frame) < u128::from(left_dip) * u128::from(clock.numerator)
            || elapsed(right.end_frame - end) < u128::from(right_dip) * u128::from(clock.numerator)
        {
            return Err("A centered dissolve cannot overlap a dip to black".into());
        }
        let get_recording = |clip: &ResolvedEpisodeClip| {
            sources
                .iter()
                .find(|source| source.id == clip.clip.source.recording)
                .ok_or("Dissolve recording is unavailable")
        };
        let left_source = get_recording(left)?;
        let right_source = get_recording(right)?;
        if (left_source.width, left_source.height, left_source.rotation)
            != (
                right_source.width,
                right_source.height,
                right_source.rotation,
            )
        {
            return Err("Recordings in a dissolve must have matching picture geometry".into());
        }
        for (clip, source) in [(left, left_source), (right, right_source)] {
            // Check the whole half-open source interval against the pinned recording.
            let (first, denominator) = picture_source_phase(clip, clock, start, 0)?;
            let (stop, _) = picture_source_phase(clip, clock, end, 0)?;
            let last = i128::from(source.duration_us)
                .checked_mul(denominator)
                .ok_or(INVALID_TIMING)?;
            if first < 0 || stop > last {
                return Err(format!(
                    "Shot {:?} has insufficient source handles for its centered dissolve",
                    clip.clip.id
                ));
            }
        }
        result.push(ResolvedEpisodeDissolve {
            from: left.clip.id.clone(),
            to: right.clip.id.clone(),
            start_frame: start,
            cut_frame: cut,
            end_frame: end,
            blend: *blend,
            outgoing_index: index,
        });
    }
    Ok(result)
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
