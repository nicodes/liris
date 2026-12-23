use std::collections::{BTreeSet, HashMap};

use serde::Serialize;
use serde_json::{Value, json};

use super::{
    AUDIO_MAX_CLIPS, AUDIO_MAX_END, Audio, Clip, WAV_IMPORT_MAX_BYTES, WavePool, pool::digest,
    validate_id, wav::Wave,
};
use crate::{Document, Layer, timeline::LayerSpan};

mod through;
pub(crate) use through::ThroughAudio;
pub(super) mod window;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
struct Timing {
    start: u32,
    offset: u32,
    length: u32,
}

impl Timing {
    fn of(clip: &Clip) -> Self {
        Self {
            start: clip.start,
            offset: clip.offset,
            length: clip.length,
        }
    }

    fn apply(self, clip: &mut Clip) {
        clip.start = self.start;
        clip.offset = self.offset;
        if clip.length != self.length {
            clip.length = self.length;
            clip.clamp_fades();
        }
    }
}

pub(crate) struct LinkedAudioEdit {
    before: Timing,
    after: Timing,
    index: usize,
}

impl LinkedAudioEdit {
    pub(crate) fn keeps_source_window(&self) -> bool {
        self.before.offset == self.after.offset && self.before.length == self.after.length
    }
}

impl Audio {
    fn linked_index(&self, layer: &str) -> Option<usize> {
        self.clips
            .iter()
            .position(|clip| clip.linked_layer.as_deref() == Some(layer))
    }
}

impl Document {
    pub(crate) fn gap_audio_extent(
        &self,
        before_frames: u32,
        fps: f64,
        edits: &[LinkedAudioEdit],
    ) -> u32 {
        let Some(audio) = &self.audio else {
            return 0;
        };
        let shifted: std::collections::HashMap<_, _> = edits
            .iter()
            .map(|edit| (edit.index, edit.after.start + edit.after.length))
            .collect();
        let frame = |samples| f64::from(samples) * fps / f64::from(audio.sample_rate);
        audio
            .clips
            .iter()
            .enumerate()
            .filter(|(_, clip)| frame(clip.start) < f64::from(before_frames))
            .map(|(index, clip)| {
                let end = shifted.get(&index).copied().unwrap_or_else(|| clip.end());
                (frame(end).ceil() as u32).min(before_frames)
            })
            .max()
            .unwrap_or(0)
    }

    pub(crate) fn conform_linked_clip_audio(&mut self, layer_index: usize) -> Result<(), String> {
        let layer = &self.layers[layer_index];
        let Some(audio) = &self.audio else {
            return Ok(());
        };
        let Some(index) = audio.linked_index(&layer.id) else {
            return Ok(());
        };
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        if clip.window_link.is_some() {
            return Err("Unlink the recorder window before retiming the picture".into());
        }
        if clip.bwf.is_some() {
            return Err("clip speed cannot preserve linked Broadcast Wave time references".into());
        }
        let sequence = layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .ok_or("retimed source is missing")?;
        let retime = sequence.retime.as_ref().ok_or("clip speed is missing")?;
        let fps = self.require_timeline()?.fps;
        let source = clip.retime_source.as_ref().unwrap_or(&clip.asset);
        let wave = self
            .audio_assets
            .0
            .get(source)
            .ok_or("missing original soundtrack")?;
        let frames =
            crate::timeline::frame_sample(sequence.frames.len() as i64, audio.sample_rate, fps)
                .ceil() as u32;
        let conformed = retime_wave(wave, retime, frames, fps)?;
        let asset = digest(&conformed.bytes);
        let mut updated = clip.clone();
        updated.retime_source = Some(source.clone());
        updated.asset.clone_from(&asset);
        updated.source_frames = frames;
        let span = layer.span.ok_or("retimed picture has no span")?;
        project(&updated, layer, span, None, fps, audio.sample_rate)?.apply(&mut updated);
        updated.validate()?;
        self.audio_assets.0.insert(asset, conformed);
        self.audio_mut()?.clips[index] = updated;
        Ok(())
    }

    pub(crate) fn has_linked_audio(&self, id: &str) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| audio.linked_index(id).is_some())
    }

    pub(crate) fn has_audio_links(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| audio.clips.iter().any(|clip| clip.linked_layer.is_some()))
    }

    pub(crate) fn link_audio(&mut self, id: &str, clip_id: &str) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        let span = layer
            .span
            .ok_or("linked picture requires a timed image sequence")?;
        let timeline = self.require_timeline()?;
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let index = audio.clip_index(clip_id)?;
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        clip.require_whole_fades("Link to picture")?;
        if layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .is_some_and(|sequence| sequence.retime.is_some())
        {
            return Err("link an original soundtrack before changing picture speed".into());
        }
        if clip.linked_layer.is_some() || audio.linked_index(id).is_some() {
            return Err("picture or audio clip already has a link; unlink it first".into());
        }
        let timing = project(clip, layer, span, None, timeline.fps, audio.sample_rate)?;
        if timing != Timing::of(clip) {
            return Err("audio clip start, trim and duration must align with the picture span before linking".into());
        }
        self.audio_mut()?.clips[index].linked_layer = Some(id.to_owned());
        Ok(())
    }

    pub(crate) fn link_mov_soundtrack_if_aligned(
        &mut self,
        id: &str,
        frames: u32,
    ) -> Result<(), String> {
        let timeline = self.require_timeline()?;
        let audio = self
            .audio
            .as_ref()
            .ok_or("document has no MOV soundtrack")?;
        let track = &audio.clips[audio.clip_index("soundtrack")?];
        let nominal =
            crate::timeline::frame_sample(i64::from(frames), audio.sample_rate, timeline.fps)
                .floor() as u32;
        if track.source_frames.abs_diff(nominal) <= 1 {
            self.link_audio(id, "soundtrack")?;
        }
        Ok(())
    }

    pub(crate) fn append_placed_mov_audio(
        &mut self,
        layer_index: usize,
        source: Audio,
        assets: &WavePool,
    ) -> Result<(), String> {
        let sample_rate = source.sample_rate;
        let [mut clip]: [Clip; 1] = source
            .clips
            .try_into()
            .map_err(|_| "placed MOV requires one aligned soundtrack")?;
        let layer = &self.layers[layer_index];
        if clip.linked_layer.as_deref() != Some(layer.id.as_str()) {
            return Err("placed MOV requires an aligned soundtrack".into());
        }
        let span = layer.span.ok_or("placed movie has no timed span")?;
        let timing = project(
            &clip,
            layer,
            span,
            None,
            self.require_timeline()?.fps,
            sample_rate,
        )?;
        clip.id.clone_from(&layer.id);
        timing.apply(&mut clip);
        clip.validate()?;
        let audio = self.audio.get_or_insert_with(|| Audio::new(sample_rate));
        if audio.sample_rate != sample_rate {
            return Err(format!(
                "MOV audio sample rate {sample_rate} does not match project rate {}; use silent placement",
                audio.sample_rate
            ));
        }
        if audio.clips.len() == AUDIO_MAX_CLIPS {
            return Err(format!("document exceeds the {AUDIO_MAX_CLIPS} clip limit"));
        }
        if audio.clips.iter().any(|existing| existing.id == clip.id) {
            return Err(format!("duplicate audio clip ID {:?}", clip.id));
        }
        self.audio_assets.merge(assets);
        audio.clips.push(clip);
        Ok(())
    }

    pub(crate) fn unlink_audio(&mut self, id: &str) -> Result<(), String> {
        self.unlocked_index(id)?;
        let audio = self.audio_mut()?;
        let index = audio
            .linked_index(id)
            .ok_or_else(|| format!("layer {id:?} has no linked audio"))?;
        let clip = &mut audio.clips[index];
        clip.require_unlocked()?;
        clip.linked_layer = None;
        clip.window_link = None;
        Ok(())
    }

    pub(crate) fn validate_audio_links(&self) -> Result<(), String> {
        if !self.has_audio_links() {
            return Ok(());
        }
        let audio = self.audio.as_ref().expect("linked audio session");
        let timeline = self.require_timeline()?;
        let mut links = HashMap::new();
        for clip in &audio.clips {
            if let Some(id) = &clip.linked_layer
                && links.insert(id.as_str(), clip).is_some()
            {
                return Err(format!("multiple audio clips link to picture layer {id:?}"));
            }
        }
        for layer in &self.layers {
            if let Some(clip) = links.remove(layer.id.as_str()) {
                let span = layer
                    .span
                    .ok_or("linked picture requires a timed image sequence")?;
                let timing = project(clip, layer, span, None, timeline.fps, audio.sample_rate)?;
                if timing != Timing::of(clip) {
                    return Err(format!(
                        "linked audio clip {:?} is out of sync with picture {:?}",
                        clip.id, layer.id
                    ));
                }
            }
        }
        if !links.is_empty() {
            return Err("linked audio refers to a missing picture layer".into());
        }
        Ok(())
    }

    /// Repairs only sample ranges that exactly match the previous projection on load.
    pub(crate) fn normalize_loaded_audio_links(&mut self) -> Result<(), String> {
        if !self.has_audio_links() {
            return Ok(());
        }
        let timeline = self.require_timeline()?;
        timeline.validate()?;
        let audio = self.audio.as_mut().expect("linked audio session");
        audio.validate()?;
        let layers: HashMap<_, _> = self
            .layers
            .iter()
            .map(|layer| (layer.id.as_str(), layer))
            .collect();
        for clip in &mut audio.clips {
            let Some(id) = clip.linked_layer.as_deref() else {
                continue;
            };
            let layer = layers
                .get(id)
                .ok_or("linked audio refers to a missing picture layer")?;
            let span = layer
                .span
                .ok_or("linked picture requires a timed image sequence")?;
            span.validate(timeline)?;
            let corrected = project(clip, layer, span, None, timeline.fps, audio.sample_rate)?;
            let stored = Timing::of(clip);
            if corrected != stored {
                if clip.window_link.is_some() {
                    return Err(format!(
                        "Linked recorder {:?} disagrees with its saved window anchor",
                        clip.id
                    ));
                }
                let old = project_timing(
                    clip,
                    layer,
                    span,
                    None,
                    timeline.fps,
                    audio.sample_rate,
                    Projection::Legacy,
                )?;
                if old != stored {
                    return Err(format!(
                        "linked audio clip {:?} is out of sync with picture {id:?}",
                        clip.id
                    ));
                }
                corrected.apply(clip);
            }
        }
        Ok(())
    }

    pub(crate) fn plan_linked_audio(
        &self,
        layer_index: usize,
        span: Option<LayerSpan>,
        origin: Option<i64>,
    ) -> Result<Option<LinkedAudioEdit>, String> {
        let layer = &self.layers[layer_index];
        let Some(audio) = &self.audio else {
            return Ok(None);
        };
        let Some(index) = audio.linked_index(&layer.id) else {
            return Ok(None);
        };
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        let span = span.ok_or("linked picture cannot lose its timed span")?;
        let timing = project(
            clip,
            layer,
            span,
            origin,
            self.require_timeline()?.fps,
            audio.sample_rate,
        )?;
        Ok(Some(LinkedAudioEdit {
            before: Timing::of(clip),
            after: timing,
            index,
        }))
    }

    pub(crate) fn plan_independent_audio_ripple(
        &self,
        boundary: u32,
        deleted: Option<LayerSpan>,
        shift: i64,
        participates: impl Fn(&str) -> bool,
    ) -> Result<Vec<LinkedAudioEdit>, String> {
        let Some(audio) = self.audio.as_ref() else {
            return Ok(Vec::new());
        };
        if shift == 0 {
            return Ok(Vec::new());
        }
        let fps = self.require_timeline()?.fps;
        let floor =
            |frame| crate::timeline::frame_sample(frame, audio.sample_rate, fps).floor() as i64;
        let boundary = floor(i64::from(boundary));
        let deleted =
            deleted.map(|span| (floor(i64::from(span.start)), floor(i64::from(span.end))));
        let mut edits = Vec::new();
        for (index, clip) in audio
            .clips
            .iter()
            .enumerate()
            .filter(|(_, clip)| clip.linked_layer.is_none() && participates(&clip.id))
        {
            let start = i64::from(clip.start);
            if deleted.is_some_and(|(begin, end)| start < end && i64::from(clip.end()) > begin) {
                return Err(format!(
                    "audio clip {:?} overlaps the deleted ripple interval",
                    clip.id
                ));
            }
            if start < boundary {
                continue;
            }
            clip.require_unlocked()?;
            let estimate =
                (f64::from(clip.start) * fps / f64::from(audio.sample_rate)).floor() as i64;
            // floor-projecting a frame may put its sample fractionally before
            // that frame when converting back. Recover the precise boundary.
            let frame = if floor(estimate + 1) <= start {
                estimate + 1
            } else {
                estimate
            };
            let target = frame + shift;
            let sample = floor(target) + (start - floor(frame));
            if target < 0
                || sample < 0
                || sample + i64::from(clip.length) > i64::from(AUDIO_MAX_END)
            {
                return Err(format!(
                    "ripple would move audio clip {:?} outside valid sample bounds",
                    clip.id
                ));
            }
            let before = Timing::of(clip);
            edits.push(LinkedAudioEdit {
                before,
                after: Timing {
                    start: sample as u32,
                    ..before
                },
                index,
            });
        }
        Ok(edits)
    }

    pub(crate) fn linked_audio_preview(&self, edit: &LinkedAudioEdit) -> Value {
        let audio = self.audio.as_ref().expect("planned linked audio session");
        let clip = &audio.clips[edit.index];
        json!({"id":clip.id, "linked_layer":clip.linked_layer, "before":edit.before, "after":edit.after})
    }

    pub(crate) fn apply_linked_audio(&mut self, edit: Option<LinkedAudioEdit>) {
        if let Some(edit) = edit {
            let audio = self.audio.as_mut().expect("planned linked audio session");
            edit.after.apply(&mut audio.clips[edit.index]);
        }
    }

    pub(crate) fn collect_scene_audio_ids(&self, ids: &mut BTreeSet<String>) {
        if let Some(audio) = &self.audio {
            ids.extend(audio.clips.iter().map(|clip| clip.id.clone()));
        }
    }

    pub(crate) fn check_scene_audio_split(
        &self,
        layer_index: usize,
        frame: u32,
    ) -> Result<(), String> {
        let layer = &self.layers[layer_index];
        let Some(audio) = &self.audio else {
            return Ok(());
        };
        let Some(index) = audio.linked_index(&layer.id) else {
            return Ok(());
        };
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        let (left, right) = self.linked_split_timing(clip, layer, frame, audio.sample_rate)?;
        if clip.fade_in.is_some_and(|fade| fade.length > left.length)
            || clip.fade_out.is_some_and(|fade| fade.length > right.length)
        {
            return Err("The cut crosses a linked audio fade. Leave this cut unchecked to preserve the mix.".into());
        }
        Ok(())
    }

    pub(crate) fn check_linked_range_boundary(
        &self,
        layer_index: usize,
        boundary: u32,
    ) -> Result<(), String> {
        let layer = &self.layers[layer_index];
        let Some(audio) = &self.audio else {
            return Ok(());
        };
        let Some(index) = audio.linked_index(&layer.id) else {
            return Ok(());
        };
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        if clip.fade_in.is_some() || clip.fade_out.is_some() {
            return Err(format!(
                "Range cut would reshape a linked audio fade on {:?}",
                clip.id
            ));
        }
        self.linked_split_timing(clip, layer, boundary, audio.sample_rate)?;
        Ok(())
    }

    pub(crate) fn split_linked_audio(
        &mut self,
        layer_index: usize,
        frame: u32,
        new_id: &str,
    ) -> Result<(), String> {
        let layer = &self.layers[layer_index];
        let Some(audio) = &self.audio else {
            return Ok(());
        };
        let Some(index) = audio.linked_index(&layer.id) else {
            return Ok(());
        };
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        validate_id(new_id)?;
        if audio.clips.iter().any(|clip| clip.id == new_id) {
            return Err(format!("duplicate audio clip ID {new_id:?}"));
        }
        if audio.clips.len() >= AUDIO_MAX_CLIPS {
            return Err(format!("document exceeds the {AUDIO_MAX_CLIPS} clip limit"));
        }
        let (left, right) = self.linked_split_timing(clip, layer, frame, audio.sample_rate)?;
        let mut right_clip = clip.clone();
        let prior_id = clip.id.clone();
        right_clip.id = new_id.to_owned();
        right_clip.linked_layer = Some(new_id.to_owned());
        right_clip.fade_in = None;
        right.apply(&mut right_clip);
        let audio = self.audio_mut()?;
        audio.clips[index].fade_out = None;
        left.apply(&mut audio.clips[index]);
        audio.clips.insert(index + 1, right_clip);
        self.inherit_saved_track(
            crate::timeline::saved_tracks::TrackKind::Audio,
            &prior_id,
            new_id,
        );
        Ok(())
    }

    fn linked_split_timing(
        &self,
        clip: &Clip,
        layer: &Layer,
        frame: u32,
        sample_rate: u32,
    ) -> Result<(Timing, Timing), String> {
        let span = layer
            .span
            .ok_or("linked picture requires a timed image sequence")?;
        let fps = self.require_timeline()?.fps;
        let left = project(
            clip,
            layer,
            LayerSpan {
                start: span.start,
                end: frame,
            },
            None,
            fps,
            sample_rate,
        )?;
        let right = project(
            clip,
            layer,
            LayerSpan {
                start: frame,
                end: span.end,
            },
            None,
            fps,
            sample_rate,
        )?;
        if left.start != clip.start
            || left.offset != clip.offset
            || left.start + left.length != right.start
            || left.offset + left.length != right.offset
            || left.length + right.length != clip.length
        {
            return Err("linked split cannot preserve the original sample coverage".into());
        }
        Ok((left, right))
    }
}

#[derive(Clone, Copy)]
enum Projection {
    Strict,
    Linked,
    Legacy,
}

fn retime_wave(
    source: &Wave,
    retime: &crate::raster::Retime,
    frames: u32,
    fps: f64,
) -> Result<Wave, String> {
    let format = source.format;
    let sample_bytes = format.depth.sample_bytes();
    let stride = sample_bytes * usize::from(format.channels);
    let bytes = frames as usize * stride;
    if bytes + format.depth.header_bytes() > WAV_IMPORT_MAX_BYTES {
        return Err("retimed soundtrack exceeds the 16 MiB audio budget".into());
    }
    let samples_per_frame = f64::from(format.sample_rate) / fps;
    let (first, last) = retime.source_range();
    let snap_sample = |frame: f64| {
        let position = frame * samples_per_frame;
        let nearest = position.round();
        if (position - nearest).abs() <= 2.0 * f64::EPSILON * position.abs() {
            nearest
        } else {
            position
        }
    };
    let first = snap_sample(first);
    let last = snap_sample(last);
    let begin_sample = first.ceil() as u32;
    let end_sample = (last.ceil() as u32).min(format.frames);
    if last > f64::from(format.frames) + 1.0 {
        return Err("retimed clip exceeds original soundtrack bounds".into());
    }
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(bytes)
        .map_err(|_| "could not allocate retimed soundtrack")?;
    let decode = format.depth.decoder();
    let ratio = if retime.minimum_frame_adjusted() {
        (last - first) / f64::from(frames)
    } else {
        retime.playback_ratio()
    };
    if retime.preserve_pitch && retime.rate() != 100.0 && begin_sample < end_sample {
        let requested_frames = ((last - first) / ratio).ceil() as u32;
        let stretch_frames = if retime.duration == crate::raster::DurationPolicy::WholeFrames
            && !retime.minimum_frame_adjusted()
        {
            requested_frames
        } else {
            frames.min(requested_frames)
        };
        let source = super::pitch::Source::new(source, begin_sample, end_sample, retime.reverse);
        super::pitch::stretch(&source, stretch_frames, |sample| {
            if samples.len() < bytes {
                for value in &sample[..usize::from(format.channels)] {
                    format.depth.encode(*value, &mut samples, "retimed WAV")?;
                }
            }
            Ok(())
        })?;
        samples.resize(bytes, 0);
        return Wave::from_samples(super::wav::Format { frames, ..format }, &samples, true);
    }
    for frame in 0..frames {
        let elapsed = f64::from(frame) * ratio;
        let position = if retime.reverse {
            last - 1.0 - elapsed
        } else {
            first + elapsed
        };
        if begin_sample >= end_sample
            || elapsed >= last - first
            || position >= f64::from(format.frames)
        {
            samples.resize(samples.len() + stride, 0);
            continue;
        }
        let base = position.floor();
        let fraction = position - base;
        // Both interpolation taps must stay inside the selected half-open range.
        let tap = |position: f64| (position as u32).clamp(begin_sample, end_sample - 1);
        let a = source.samples(tap(base), 1);
        let b = source.samples(tap(base + 1.0), 1);
        for (a, b) in a
            .chunks_exact(sample_bytes)
            .zip(b.chunks_exact(sample_bytes))
        {
            let before = decode(a);
            format.depth.encode(
                before + (decode(b) - before) * fraction,
                &mut samples,
                "retimed WAV",
            )?;
        }
    }
    Wave::from_samples(super::wav::Format { frames, ..format }, &samples, true)
}

fn project(
    clip: &Clip,
    layer: &Layer,
    span: LayerSpan,
    origin: Option<i64>,
    fps: f64,
    sample_rate: u32,
) -> Result<Timing, String> {
    if let Some(anchor) = clip.window_link {
        return anchor.project(clip, layer, span, origin, fps, sample_rate);
    }
    let mode = if clip.linked_layer.is_some() {
        Projection::Linked
    } else {
        Projection::Strict
    };
    project_timing(clip, layer, span, origin, fps, sample_rate, mode)
}

fn project_timing(
    clip: &Clip,
    layer: &Layer,
    span: LayerSpan,
    origin: Option<i64>,
    fps: f64,
    sample_rate: u32,
    mode: Projection,
) -> Result<Timing, String> {
    let sequence = layer
        .raster
        .as_ref()
        .and_then(|raster| raster.sequence.as_ref())
        .ok_or("linked picture requires a timed image sequence")?;
    let origin = origin.unwrap_or(sequence.start);
    let frames = sequence.frames.len() as i64;
    let source_end = origin
        .checked_add(frames)
        .ok_or("linked picture source overflows")?;
    if i64::from(span.start) < origin || i64::from(span.end) > source_end || span.start >= span.end
    {
        return Err("linked picture span exceeds the sequence source".into());
    }
    let legacy = |frame| crate::timeline::legacy_frame_sample(frame, sample_rate, fps);
    let position = |frame| match mode {
        Projection::Legacy => legacy(frame),
        _ => crate::timeline::frame_sample(frame, sample_rate, fps),
    };
    let floor = |frame| position(frame).floor() as i64;
    let frame_aligned = sequence
        .retime
        .as_ref()
        .is_some_and(|retime| retime.duration == crate::raster::DurationPolicy::WholeFrames);
    let nominal_frames = floor(frames);
    let source_samples = i64::from(clip.source_frames);
    let legacy_nominal = legacy(frames).floor() as i64;
    let historical_source_length = matches!(mode, Projection::Linked)
        && legacy_nominal != nominal_frames
        && source_samples.abs_diff(legacy_nominal) <= 1;
    if source_samples.abs_diff(nominal_frames) > 1 && !historical_source_length {
        return Err("audio source duration does not match the full picture sequence".into());
    }
    let origin_samples = if frame_aligned {
        floor(origin)
    } else {
        position(origin).ceil() as i64
    };
    let source_limit = origin_samples + source_samples;
    let start = floor(i64::from(span.start)).max(origin_samples);
    let end =
        if !frame_aligned && i64::from(span.end) == source_end && source_samples > nominal_frames {
            // A rebased MOV excerpt can contain one more PCM sample than floor(N·rate/fps).
            // Keep that actual tail when the final source frame remains exposed.
            source_limit
        } else {
            floor(i64::from(span.end)).min(source_limit)
        };
    if start < 0 || end <= start || end > i64::from(AUDIO_MAX_END) {
        return Err("linked audio span exceeds valid sample bounds".into());
    }
    Ok(Timing {
        start: start as u32,
        offset: (start - origin_samples) as u32,
        length: (end - start) as u32,
    })
}

pub(crate) struct ImportedAudio<'a> {
    pub(crate) id: &'a str,
    pub(crate) name: Option<&'a str>,
    pub(crate) locked: bool,
    pub(crate) timing: (u32, u32, u32),
    pub(crate) picture: Option<usize>,
}

impl Document {
    pub(crate) fn append_otio_audio(
        &mut self,
        source: &Document,
        imported: ImportedAudio<'_>,
    ) -> Result<(u32, u32, u32), String> {
        let source_audio = source
            .audio
            .as_ref()
            .ok_or("missing imported audio source")?;
        let mut clip = source_audio
            .clips
            .first()
            .cloned()
            .ok_or("missing imported audio clip")?;
        clip.id = imported.id.into();
        clip.name = imported.name.map(str::to_owned);
        clip.locked = imported.locked;
        let (start, offset, length) = imported.timing;
        let timing = if let Some(index) = imported.picture {
            let layer = &self.layers[index];
            let span = layer.span.ok_or("linked OTIO picture lacks a timed span")?;
            let timing = project(
                &clip,
                layer,
                span,
                None,
                self.require_timeline()?.fps,
                source_audio.sample_rate,
            )?;
            clip.linked_layer = Some(layer.id.clone());
            timing
        } else {
            Timing {
                start,
                offset,
                length,
            }
        };
        timing.apply(&mut clip);
        clip.validate()?;
        let audio = self
            .audio
            .get_or_insert_with(|| Audio::new(source_audio.sample_rate));
        if audio.sample_rate != source_audio.sample_rate {
            return Err("imported audio sample rate does not match the project".into());
        }
        if audio.clips.len() >= AUDIO_MAX_CLIPS {
            return Err(format!(
                "import exceeds the {AUDIO_MAX_CLIPS} audio clip limit"
            ));
        }
        if audio.clips.iter().any(|item| item.id == clip.id) {
            return Err(format!("duplicate imported audio clip ID {:?}", clip.id));
        }
        self.audio_assets.merge(&source.audio_assets);
        audio.clips.push(clip);
        Ok((timing.start, timing.offset, timing.length))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::{Format, WavDepth, WavPlacement, header};
    use super::*;
    use crate::{png_render::encode_png, raster::SequencePlacement};

    #[test]
    fn retime_audio_excludes_both_sides_of_a_trim_at_integer_and_fractional_speeds() {
        let sequence = crate::raster::Sequence {
            start: 0,
            frames: std::sync::Arc::new((0..3).map(|i| i.to_string()).collect()),
            retime: None,
            frame_hold: None,
        };
        let span = LayerSpan { start: 1, end: 2 };
        let sample_rate = 48_000;
        let frames = 6_000;
        let format = Format {
            channels: 2,
            sample_rate,
            frames,
            depth: WavDepth::Pcm16,
        };
        let mut samples = Vec::new();
        for index in 0..frames {
            let value: i16 = match index {
                0..2_000 => -25_600,
                2_000..4_000 => 1_000 + (index - 2_000) as i16,
                _ => 25_600,
            };
            samples.extend_from_slice(&value.to_le_bytes());
            samples.extend_from_slice(&(-value).to_le_bytes());
        }
        let wav = Wave::from_samples(format, &samples, true).unwrap();
        for (rate, reverse, count, first, last) in [
            (100.0, true, 2_000, 2_999, 1_000),
            (50.0, true, 4_000, 2_999, 1_000),
            (50.0, false, 4_000, 1_000, 2_999),
        ] {
            let source = sequence
                .retimed(
                    span,
                    rate,
                    reverse,
                    false,
                    crate::raster::DurationPolicy::RoundUp,
                )
                .unwrap();
            let output = retime_wave(&wav, source.retime.as_ref().unwrap(), count, 24.0).unwrap();
            let stereo = output
                .samples(0, count)
                .chunks_exact(4)
                .map(|sample| {
                    (
                        i16::from_le_bytes([sample[0], sample[1]]),
                        i16::from_le_bytes([sample[2], sample[3]]),
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(stereo[0], (first, -first));
            assert_eq!(stereo[count as usize - 1], (last, -last));
            assert!(
                stereo
                    .iter()
                    .all(|&(left, right)| (1_000..=2_999).contains(&left) && right == -left)
            );
        }
    }

    #[test]
    fn retime_pitch_preserves_tone_stereo_phase_trim_edges_and_rounded_silence() {
        let sequence = crate::raster::Sequence {
            start: 0,
            frames: std::sync::Arc::new((0..20).map(|i| i.to_string()).collect()),
            retime: None,
            frame_hold: None,
        };
        let format = Format {
            channels: 2,
            sample_rate: 48_000,
            frames: 40_000,
            depth: WavDepth::Pcm16,
        };
        let tone = |frame: u32| {
            let phase = f64::from(frame) * std::f64::consts::TAU * 610.0 / 48_000.0;
            (11_000.0 * phase.sin()).round() as i16
        };
        let samples = (0..format.frames)
            .flat_map(|frame| {
                let value = if (8_000..32_000).contains(&frame) {
                    tone(frame)
                } else {
                    28_000
                };
                [value, -value].into_iter().flat_map(i16::to_le_bytes)
            })
            .collect::<Vec<_>>();
        let wav = Wave::from_samples(format, &samples, true).unwrap();
        let span = LayerSpan { start: 4, end: 16 };
        for (rate, reverse) in [
            (50.0, false),
            (50.0, true),
            (100.0, true),
            (137.5, false),
            (200.0, false),
            (200.0, true),
        ] {
            let sequence = sequence
                .retimed(
                    span,
                    rate,
                    reverse,
                    true,
                    crate::raster::DurationPolicy::RoundUp,
                )
                .unwrap();
            let frames = sequence.frames.len() as u32 * 2_000;
            let active = (2_400_000.0_f64 / rate).ceil() as usize;
            let retime = sequence.retime.as_ref().unwrap();
            let output = retime_wave(&wav, retime, frames, 24.0).unwrap();
            let data = output.samples(0, frames);
            assert_eq!(
                data,
                retime_wave(&wav, retime, frames, 24.0)
                    .unwrap()
                    .samples(0, frames)
            );
            let left = data
                .chunks_exact(4)
                .map(|pair| {
                    let left = i16::from_le_bytes([pair[0], pair[1]]);
                    let right = i16::from_le_bytes([pair[2], pair[3]]);
                    assert_eq!(left, -right);
                    assert!(left.abs() <= 11_000);
                    left
                })
                .collect::<Vec<_>>();
            let (first, last) = if reverse {
                (31_999, 8_000)
            } else {
                (8_000, 31_999)
            };
            assert_eq!(left[0], tone(first));
            assert_eq!(left[active - 1], tone(last));
            assert!(left[active..].iter().all(|sample| *sample == 0));
            let power = |frequency: f64| {
                let (real, imag) =
                    left[..active]
                        .iter()
                        .enumerate()
                        .fold((0.0, 0.0), |sum, (i, &sample)| {
                            let angle = std::f64::consts::TAU * frequency * i as f64 / 48_000.0;
                            let (sin, cos) = angle.sin_cos();
                            (
                                sum.0 + f64::from(sample) * cos,
                                sum.1 + f64::from(sample) * sin,
                            )
                        });
                real.hypot(imag)
            };
            assert!(
                power(610.0) > active as f64 * 2_500.0,
                "{rate}% reverse={reverse}"
            );
            assert!(power(610.0) > power(610.0 * rate / 100.0 + 30.0) * 6.0);
        }
        assert_eq!(wav.samples(0, format.frames), samples);
    }

    pub(super) fn place(doc: &mut Document, id: &str, start: u32, frames: u32) {
        let png = encode_png(1, 1, vec![21, 65, 135, 255]).unwrap();
        let images = (0..frames)
            .map(|i| (format!("still{i}.png"), png.clone()))
            .collect::<Vec<_>>();
        doc.apply_sequence(SequencePlacement::new(&images, id, start, 0.0, 0.0).unwrap())
            .unwrap();
    }

    pub(super) fn sound(doc: &mut Document, id: &str, frames: u32) {
        let mut wav = header(Format {
            sample_rate: 48_000,
            channels: 2,
            frames,
            depth: WavDepth::Pcm16,
        });
        for i in 0..frames {
            let sample = (i % 997) as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
            wav.extend_from_slice(&(-2 * sample).to_le_bytes());
        }
        doc.apply_wav(WavPlacement::new(&wav, id, 0).unwrap())
            .unwrap();
    }

    fn scene(samples: u32) -> Document {
        let mut doc = Document::new(2, 2).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":30000.0/1001.0,"frames":48})])
            .unwrap();
        place(&mut doc, "take", 0, 12);
        sound(&mut doc, "soundtrack", samples);
        doc.edit(&[json!({"op":"link","id":"@selection","clip":"soundtrack"})])
            .unwrap();
        doc
    }

    fn timing(clip: &Value) -> Value {
        json!({"start":clip["start"],"offset":clip["offset"],"length":clip["length"]})
    }

    #[test]
    fn linked_ntsc_trims_and_moves_derive_exact_boundaries_without_drift() {
        let mut doc = scene(19219);
        let initial = doc.inspect();
        doc.edit(&[json!({"op":"move_span","id":"take","start":3})])
            .unwrap();
        assert_eq!(
            timing(&doc.inspect()["audio"]["clips"][0]),
            json!({"start":4805,"offset":0,"length":19219})
        );
        doc.edit(&[json!({"op":"move_span","id":"take","start":0})])
            .unwrap();
        assert_eq!(doc.inspect(), initial);
        doc.edit(&[json!({"op":"set_span","id":"take","start":3,"end":12})])
            .unwrap();
        assert_eq!(
            timing(&doc.inspect()["audio"]["clips"][0]),
            json!({"start":4804,"offset":4804,"length":14415})
        );
        doc.edit(&[
            json!({"op":"set_span","id":"take","start":1,"end":12}),
            json!({"op":"move_span","id":"take","start":3}),
        ])
        .unwrap();
        assert_eq!(timing(&doc.inspect()["audio"]["clips"][0])["offset"], 1600);
        assert_eq!(timing(&doc.inspect()["audio"]["clips"][0])["start"], 4804);
        doc.edit(&[json!({"op":"move_span","id":"take","start":0})])
            .unwrap();
        assert_eq!(
            doc.inspect()["layers"][0]["raster"]["sequence"]["start"],
            -1
        );
        assert_eq!(
            timing(&doc.inspect()["audio"]["clips"][0]),
            json!({"start":0,"offset":1601,"length":17617})
        );
        doc.edit(&[json!({"op":"clear_span","id":"take"})]).unwrap();
        assert_eq!(
            doc.inspect()["layers"][0]["span"],
            json!({"start":0,"end":11})
        );
    }

    #[test]
    fn linked_split_preserves_real_plus_one_sample_and_outer_fades() {
        let mut doc = scene(19220);
        let bounce = doc.bounce_wav(None, None).unwrap();
        let original = doc.clone();
        doc.edit(&[json!({"op":"split_layer","id":"take","frame":5,"new_id":"right"})])
            .unwrap();
        let split = doc.inspect();
        let clips = &split["audio"]["clips"];
        assert_eq!(clips[0]["linked_layer"], "take");
        assert_eq!(clips[1]["linked_layer"], "right");
        assert_eq!(clips[1]["id"], "right");
        assert_eq!(clips[0]["length"], 8008);
        assert_eq!(clips[1]["offset"], 8008);
        assert_eq!(clips[1]["length"], 11212);
        assert_eq!(doc.bounce_wav(None, None).unwrap(), bounce);
        let serialized = serde_json::to_vec(&doc).unwrap();
        let reopened: Document = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(reopened.inspect(), split);
        assert_eq!(reopened.bounce_wav(None, None).unwrap(), bounce);

        let mut doc = original;
        doc.edit(&[
            json!({"op":"fade_clip","id":"soundtrack","side":"in","length":10000,"shape":"linear"}),
            json!({"op":"fade_clip","id":"soundtrack","side":"out","length":16000,"shape":"linear"}),
            json!({"op":"split_layer","id":"take","frame":5,"new_id":"right"}),
        ]).unwrap();
        let view = doc.inspect();
        let clips = &view["audio"]["clips"];
        assert_eq!(clips[0]["fade_in"]["length"], 8008);
        assert_eq!(clips[1]["fade_out"]["length"], 11212);
        assert!(clips[0].get("fade_out").is_none());
        assert!(clips[1].get("fade_in").is_none());
    }

    #[test]
    fn linked_operations_protect_pair_and_reject_corrupt_saved_links() {
        let mut doc = scene(19219);
        let initial = doc.inspect();
        for change in [
            json!({"op":"move_clip","id":"soundtrack","start":50}),
            json!({"op":"trim_clip","id":"soundtrack","start":0,"end":50}),
            json!({"op":"split_clip","id":"soundtrack","at":50,"new_id":"other"}),
            json!({"op":"remove_clip","id":"soundtrack"}),
            json!({"op":"delete","id":"take"}),
            json!({"op":"set_timeline","fps":30,"frames":48}),
        ] {
            assert!(doc.edit(&[change]).unwrap_err().contains("link"));
            assert_eq!(doc.inspect(), initial);
        }
        doc.edit(&[json!({"op":"set_clip","id":"soundtrack","locked":true})])
            .unwrap();
        let locked = doc.inspect();
        assert!(
            doc.preview_edit(json!({"op":"slip","id":"take","frames":0}))
                .unwrap_err()
                .contains("locked")
        );
        assert!(
            doc.edit(&[json!({"op":"split_layer","id":"take","frame":5,"new_id":"right"})])
                .is_err()
        );
        assert!(doc.edit(&[json!({"op":"unlink","id":"take"})]).is_err());
        assert_eq!(doc.inspect(), locked);
        doc.edit(&[
            json!({"op":"set_clip","id":"soundtrack","locked":false}),
            json!({"op":"set_clip","id":"soundtrack","gain_db":-3,"muted":true}),
        ])
        .unwrap();
        let saved = serde_json::to_value(&doc).unwrap();
        for (name, value) in [
            ("linked_layer", json!("missing")),
            ("start", json!(1)),
            ("offset", json!(1)),
            ("length", json!(12)),
        ] {
            let mut malformed = saved.clone();
            malformed["audio"]["clips"][0][name] = value;
            assert!(serde_json::from_value::<Document>(malformed).is_err());
        }
        doc.edit(&[
            json!({"op":"unlink","id":"take"}),
            json!({"op":"delete","id":"take"}),
            json!({"op":"move_clip","id":"soundtrack","start":1}),
        ])
        .unwrap();
        assert!(
            doc.inspect()["audio"]["clips"][0]
                .get("linked_layer")
                .is_none()
        );
    }

    #[test]
    fn linked_cut_previews_report_audio_and_clamp_to_pcm_limit() {
        let mut doc = Document::new(2, 2).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":21603})])
            .unwrap();
        place(&mut doc, "left", 21597, 4);
        place(&mut doc, "right", 21600, 3);
        sound(&mut doc, "clip", 16000);
        doc.edit(&[
            json!({"op":"set_span","id":"left","start":21597,"end":21600}),
            json!({"op":"trim_clip","id":"clip","start":0,"end":12000}),
            json!({"op":"move_clip","id":"clip","start":86388000}),
            json!({"op":"link","id":"left","clip":"clip"}),
        ])
        .unwrap();
        let initial = doc.inspect();
        let cut = json!({"op":"roll","left":"left","right":"right","frames":1});
        let preview = doc.preview_edit(cut.clone()).unwrap();
        assert_eq!(preview["max_frames"], 0);
        assert_eq!(preview["applied_frames"], 0);
        assert_eq!(
            preview["audio"],
            json!([{
                "id":"clip","linked_layer":"left",
                "before":{"start":86388000,"offset":0,"length":12000},
                "after":{"start":86388000,"offset":0,"length":12000}
            }])
        );
        doc.edit(&[cut]).unwrap();
        assert_eq!(doc.inspect(), initial);
        let slip = json!({"op":"slip","id":"left","frames":1});
        let preview = doc.preview_edit(slip.clone()).unwrap();
        assert_eq!(
            preview["audio"][0]["after"],
            json!({"start":86388000,"offset":4000,"length":12000})
        );
        doc.edit(&[slip]).unwrap();
        assert_eq!(
            timing(&doc.inspect()["audio"]["clips"][0]),
            preview["audio"][0]["after"]
        );
    }

    #[test]
    fn linked_slide_previews_and_updates_all_three_tracks() {
        let mut doc = Document::new(2, 2).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":24})])
            .unwrap();
        for (id, clip, origin) in [
            ("left", "left-sound", 0),
            ("mid", "mid-sound", 3),
            ("right", "right-sound", 6),
        ] {
            place(&mut doc, id, origin, 8);
            sound(&mut doc, clip, 32000);
            doc.edit(&[
                json!({"op":"set_span","id":id,"start":origin+1,"end":origin+4}),
                json!({"op":"trim_clip","id":clip,"start":4000,"end":16000}),
                json!({"op":"move_clip","id":clip,"start":(origin+1)*4000}),
                json!({"op":"link","id":id,"clip":clip}),
            ])
            .unwrap();
        }
        let slide = json!({"op":"slide","left":"left","id":"mid","right":"right","frames":1});
        let preview = doc.preview_edit(slide.clone()).unwrap();
        assert_eq!(
            preview["audio"][0]["after"],
            json!({"start":4000,"offset":4000,"length":16000})
        );
        assert_eq!(
            preview["audio"][1]["after"],
            json!({"start":20000,"offset":4000,"length":12000})
        );
        assert_eq!(
            preview["audio"][2]["after"],
            json!({"start":32000,"offset":8000,"length":8000})
        );
        doc.edit(&[slide]).unwrap();
        let view = doc.inspect();
        for index in 0..3 {
            assert_eq!(
                timing(&view["audio"]["clips"][index]),
                preview["audio"][index]["after"]
            );
        }
    }

    #[test]
    fn only_matching_movie_soundtracks_are_auto_linked() {
        for (samples, expected) in [
            (19218, true),
            (19219, true),
            (19220, true),
            (19217, false),
            (19221, false),
        ] {
            let mut doc = Document::new(2, 2).unwrap();
            doc.edit(&[json!({"op":"set_timeline","fps":30000.0/1001.0,"frames":12})])
                .unwrap();
            place(&mut doc, "take", 0, 12);
            sound(&mut doc, "soundtrack", samples);
            doc.link_mov_soundtrack_if_aligned("take", 12).unwrap();
            assert_eq!(doc.has_linked_audio("take"), expected);
            assert_eq!(doc.inspect()["audio"]["clips"][0]["length"], samples);
        }
    }

    #[test]
    fn exact_legacy_timing_normalizes_with_locked_fades_and_short_source() {
        let mut doc = Document::new(2, 2).unwrap();
        let fps = 24_000.0 / 1001.0;
        doc.edit(&[json!({"op":"set_timeline","fps":fps,"frames":3})])
            .unwrap();
        place(&mut doc, "take", 0, 2);
        sound(&mut doc, "old-sound", 4002);
        doc.edit(&[json!({"op":"set_span","id":"take","start":1,"end":2})])
            .unwrap();
        assert!(
            doc.edit(&[json!({"op":"link","id":"take","clip":"old-sound"})])
                .unwrap_err()
                .contains("source duration")
        );

        let audio = doc.audio.as_mut().unwrap();
        let clip = &mut audio.clips[0];
        clip.linked_layer = Some("take".into());
        clip.locked = true;
        let layer = &doc.layers[0];
        let span = layer.span.unwrap();
        let legacy = project_timing(
            clip,
            layer,
            span,
            None,
            fps,
            audio.sample_rate,
            Projection::Legacy,
        )
        .unwrap();
        legacy.apply(clip);
        clip.fade_out = Some(super::super::Fade {
            length: clip.length,
            shape: super::super::FadeShape::Linear,
            phase: None,
        });
        let stored = serde_json::to_value(&doc).unwrap();
        assert_eq!(stored["audio"]["clips"][0]["start"], 2001);
        assert_eq!(stored["audio"]["clips"][0]["length"], 2001);
        let mut loaded: Document = serde_json::from_value(stored.clone()).unwrap();
        let state = loaded.inspect();
        let fixed = &state["audio"]["clips"][0];
        assert_eq!(fixed["start"], 2002);
        assert_eq!(fixed["offset"], 2002);
        assert_eq!(fixed["length"], 2000);
        assert_eq!(fixed["fade_out"]["length"], 2000);
        assert_eq!(fixed["locked"], true);
        let saved_again = serde_json::to_value(&loaded).unwrap();
        let loaded_again: Document = serde_json::from_value(saved_again).unwrap();
        assert_eq!(loaded_again.inspect(), state);

        for (field, bad) in [
            ("offset", json!(2000)),
            ("start", json!(1999)),
            ("fade_out", json!({"length":2002,"shape":"linear"})),
        ] {
            let mut corrupted = stored.clone();
            corrupted["audio"]["clips"][0][field] = bad;
            assert!(serde_json::from_value::<Document>(corrupted).is_err());
        }
        let mut corrupted = stored;
        corrupted["layers"][0]["span"]["end"] = json!(4);
        assert!(serde_json::from_value::<Document>(corrupted).is_err());
        loaded
            .edit(&[
                json!({"op":"set_clip","id":"old-sound","locked":false}),
                json!({"op":"set_span","id":"take","start":0,"end":2}),
            ])
            .unwrap();
        assert_eq!(loaded.inspect()["audio"]["clips"][0]["length"], 4002);
        loaded.edit(&[json!({"op":"unlink","id":"take"})]).unwrap();
        assert!(
            loaded
                .edit(&[json!({"op":"link","id":"take","clip":"old-sound"})])
                .is_err()
        );
    }
}

#[cfg(test)]
mod window_tests {
    use super::tests::{place, sound};
    use super::*;

    #[test]
    fn calibrated_window_link_preserves_distinct_sources_through_move_trim_and_split() {
        for (num, den) in [(24_i64, 1_i64), (30_000, 1_001)] {
            let mut doc = Document::new(2, 2).unwrap();
            let clock = |frame: i64| (frame * 48_000 * den).div_euclid(num) as u32;
            doc.edit(&[json!({"op":"set_timeline","fps":num as f64/den as f64,"frames":36})])
                .unwrap();
            place(&mut doc, "camera", 1, 15);
            sound(&mut doc, "field", 19_000);
            doc.edit(&[json!({"op":"set_span","id":"camera","start":4,"end":11})])
                .unwrap();
            let clip = &mut doc.audio.as_mut().unwrap().clips[0];
            clip.start = clock(4);
            clip.offset = 4321;
            clip.length = clock(11) - clock(4);
            let before = doc.bounce_wav(None, None).unwrap();
            let plan = doc.preview_audio_window_link("camera", "field").unwrap();
            assert_eq!(plan["picture_source_frames"], json!([3, 10]));
            assert_eq!(
                plan["recorder_source_samples"],
                json!([4321, 4321 + clock(11) - clock(4)])
            );
            doc.link_audio_windows("camera", "field").unwrap();
            doc.validate_audio_links().unwrap();
            assert_eq!(doc.bounce_wav(None, None).unwrap(), before);
            let saved = serde_json::to_value(&doc).unwrap();
            doc = serde_json::from_value(saved.clone()).unwrap();
            let error = doc
                .edit(&[json!({"op":"set_span","id":"camera","start":1,"end":11})])
                .unwrap_err();
            assert!(error.contains("recorder source window"), "{error}");
            assert_eq!(serde_json::to_value(&doc).unwrap(), saved);

            for start in [7, 2, 9, 4] {
                doc.edit(&[json!({"op":"move_span","id":"camera","start":start})])
                    .unwrap();
                let clip = &doc.audio.as_ref().unwrap().clips[0];
                assert_eq!(Timing::of(clip).offset, 4321);
                assert_eq!(clip.start, clock(start));
                assert_eq!(clip.length, clock(11) - clock(4));
            }
            assert_eq!(doc.bounce_wav(None, None).unwrap(), before);
            doc.edit(&[json!({"op":"set_span","id":"camera","start":5,"end":11})])
                .unwrap();
            let trimmed = doc.bounce_wav(None, None).unwrap();
            assert_eq!(
                doc.audio.as_ref().unwrap().clips[0].offset,
                4321 + clock(5) - clock(4)
            );
            doc.edit(&[json!({"op":"split_layer","id":"camera","new_id":"tail","frame":8})])
                .unwrap();
            let clips = &doc.audio.as_ref().unwrap().clips;
            assert_eq!(clips[0].start + clips[0].length, clips[1].start);
            assert_eq!(clips[0].offset + clips[0].length, clips[1].offset);
            assert_eq!(doc.bounce_wav(None, None).unwrap(), trimmed);
            assert!(
                doc.export_otio()
                    .unwrap_err()
                    .contains("independently anchored")
            );
            assert!(
                doc.export_fcpxml()
                    .unwrap_err()
                    .contains("independently anchored")
            );
            doc.unlink_audio("camera").unwrap();
            doc.unlink_audio("tail").unwrap();
            assert!(!doc.has_window_audio_links());
            assert_eq!(doc.bounce_wav(None, None).unwrap(), trimmed);
        }
    }
}
