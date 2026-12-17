use crate::{
    Document, Layer, SEQUENCE_MAX_FRAMES,
    audio::{Audio, WavePool},
    raster::Assets,
    timeline::{LayerSpan, MAX_TIMELINE_FRAMES, Timeline},
    valid_layer_id,
};

/// Movie media prepared for placement into an existing timeline.
pub struct MovPlacement {
    layer: Layer,
    fps: f64,
    assets: Assets,
    audio: Option<Audio>,
    audio_assets: WavePool,
}

impl MovPlacement {
    pub(crate) fn new(
        bytes: &[u8],
        id: &str,
        start: u32,
        from: u32,
        to: Option<u32>,
        silent: bool,
    ) -> Result<Self, String> {
        Self::prepare(id, start, from, to, || {
            Document::read_mov(bytes, id, !silent)
        })
    }

    pub(crate) fn compressed(
        bytes: &[u8],
        id: &str,
        start: u32,
        from: u32,
        to: Option<u32>,
        silent: bool,
    ) -> Result<Self, String> {
        Self::prepare(id, start, from, to, || {
            crate::CodecTools::discover()?
                .read_movie(bytes, id, !silent)
                .map(|movie| movie.document)
        })
    }

    fn prepare(
        id: &str,
        start: u32,
        from: u32,
        to: Option<u32>,
        read: impl FnOnce() -> Result<Document, String>,
    ) -> Result<Self, String> {
        if !valid_layer_id(id) {
            return Err(format!("invalid MOV layer ID {id:?}"));
        }
        if start >= MAX_TIMELINE_FRAMES {
            return Err("MOV placement start exceeds the timeline limit".into());
        }
        if from >= SEQUENCE_MAX_FRAMES as u32
            || to.is_some_and(|to| to < from || to >= SEQUENCE_MAX_FRAMES as u32)
        {
            return Err("invalid inclusive MOV source range".into());
        }
        let mut source = read()?;
        let timeline = source.require_timeline()?;
        let to = to.unwrap_or(timeline.frames - 1);
        if from > to || to >= timeline.frames {
            return Err(format!(
                "MOV source range must be within 0–{}",
                timeline.frames - 1
            ));
        }
        let end = start + (to - from + 1);
        if end > MAX_TIMELINE_FRAMES {
            return Err("MOV placement exceeds the timeline frame limit".into());
        }
        if source.audio.is_some() && !source.has_linked_audio(id) {
            return Err("MOV soundtrack is not aligned with a multi-frame image sequence; use silent placement".into());
        }
        let mut layer = source
            .layers
            .pop()
            .ok_or("MOV import produced no picture layer")?;
        layer.span = Some(LayerSpan { start, end });
        if let Some(sequence) = layer
            .raster
            .as_mut()
            .and_then(|raster| raster.sequence.as_mut())
        {
            sequence.start = i64::from(start) - i64::from(from);
        }
        Ok(Self {
            layer,
            fps: timeline.fps,
            assets: source.assets,
            audio: source.audio,
            audio_assets: source.audio_assets,
        })
    }
}

impl Document {
    pub(crate) fn apply_mov_placement(&mut self, placement: MovPlacement) -> Result<(), String> {
        let MovPlacement {
            layer,
            fps,
            assets,
            audio,
            audio_assets,
        } = placement;
        let timeline = self.require_timeline()?;
        // Allow floating-point representation drift around the same rate, not
        // retiming between nearby rates such as 29.97 and 30000/1001.
        let tolerance = 8.0 * f64::EPSILON * fps.max(timeline.fps);
        if (timeline.fps - fps).abs() > tolerance {
            return Err(format!(
                "MOV frame rate {fps} does not match timeline frame rate {}",
                timeline.fps
            ));
        }
        let span = layer.span.ok_or("MOV placement has no timed span")?;
        let id = layer.id.clone();
        self.set_timeline(Timeline {
            frames: timeline.frames.max(span.end),
            ..timeline
        })?;
        let index = self.layers.len();
        self.append(layer)?;
        self.assets.merge(&assets);
        if !self.assets.within_limits() {
            return Err("MOV placement exceeds the embedded PNG asset limit".into());
        }
        if let Some(audio) = audio {
            self.append_placed_mov_audio(index, audio, &audio_assets)?;
        }
        self.selection = Some(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{AnimationOptions, audio::WavPlacement, mov_import::tests::source};

    fn target(fps: f64) -> Document {
        let mut doc = Document::new(40, 32).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"existing","kind":"rectangle","x":1,"y":1,"width":2,"height":2}),
            json!({"op":"set_timeline","fps":fps,"frames":5}),
        ]).unwrap();
        doc
    }

    fn timing(clip: &Value) -> Value {
        json!({"start":clip["start"],"offset":clip["offset"],"length":clip["length"]})
    }

    #[test]
    fn movie_placement_retains_both_source_handles_and_matches_trim_then_move() {
        let bytes = source(12, true)
            .render_mov(AnimationOptions::default(), 90, true)
            .unwrap();
        let mut reference = Document::from_mov(&bytes, "media").unwrap();
        let fps = reference.require_timeline().unwrap().fps;
        reference
            .edit(&[
                json!({"op":"set_timeline","fps":fps,"frames":48}),
                json!({"op":"set_span","id":"media","start":3,"end":5}),
                json!({"op":"move_span","id":"media","start":8}),
            ])
            .unwrap();
        let original = reference.inspect();
        let mut doc = target(fps);
        let existing = doc.inspect()["layers"][0].clone();
        doc.apply_mov_placement(MovPlacement::new(&bytes, "take", 8, 3, Some(4), false).unwrap())
            .unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][0], existing);
        assert_eq!(state["width"], 40);
        assert_eq!(state["layers"][1]["width"], 16.0);
        assert_eq!(state["layers"][1]["height"], 12.0);
        assert_eq!(state["layers"][1]["x"], 0.0);
        assert_eq!(state["layers"][1]["y"], 0.0);
        assert_eq!(state["timeline"]["frames"], 10);
        assert_eq!(state["selection"], "take");
        assert_eq!(
            state["layers"][1]["raster"],
            original["layers"][0]["raster"]
        );
        assert_eq!(
            state["layers"][1]["raster"]["sequence"]["frames"]
                .as_array()
                .unwrap()
                .len(),
            12
        );
        let placed = &state["audio"]["clips"][0];
        assert_eq!(placed["id"], "take");
        assert_eq!(placed["linked_layer"], "take");
        assert_eq!(timing(placed), timing(&original["audio"]["clips"][0]));
        assert_eq!(
            doc.bounce_wav(None, None).unwrap(),
            reference.bounce_wav(None, None).unwrap()
        );
        for frame in 8..=9 {
            assert_eq!(
                doc.sample_frame(frame).unwrap()["layers"][1]["raster"]["frame_asset"],
                reference.sample_frame(frame).unwrap()["layers"][0]["raster"]["frame_asset"]
            );
        }
        doc.validate().unwrap();

        let asset_bytes = doc.assets.field_bytes();
        let audio_bytes = doc.audio_assets.field_bytes();
        doc.apply_mov_placement(MovPlacement::new(&bytes, "other", 2, 4, Some(4), false).unwrap())
            .unwrap();
        assert_eq!(doc.assets.field_bytes(), asset_bytes);
        assert_eq!(doc.audio_assets.field_bytes(), audio_bytes);
        assert_eq!(
            doc.inspect()["layers"][2]["raster"]["sequence"]["frames"]
                .as_array()
                .unwrap()
                .len(),
            12
        );
        assert_eq!(
            doc.inspect()["layers"][2]["span"],
            json!({"start":2,"end":3})
        );
        assert_eq!(
            doc.inspect()["layers"][2]["raster"]["sequence"]["start"],
            -2
        );
        assert_eq!(doc.inspect()["timeline"]["frames"], 10);
        doc.validate().unwrap();
    }

    #[test]
    fn rejects_incompatible_fps_sources_rates_and_bounds_but_can_place_silent_still() {
        let movie = source(3, true)
            .render_mov(AnimationOptions::default(), 90, true)
            .unwrap();
        let fps: f64 = 30_000.0 / 1001.0;
        for (start, from, to) in [
            (0, 2, Some(1)),
            (0, 3, None),
            (0, 0, Some(3)),
            (999_999, 0, None),
            (u32::MAX, 0, None),
        ] {
            assert!(MovPlacement::new(&movie, "bad", start, from, to, false).is_err());
        }
        for mut target in [target(29.97), Document::new(16, 12).unwrap()] {
            assert!(
                target
                    .apply_mov_placement(MovPlacement::new(&movie, "a", 0, 0, None, false).unwrap())
                    .is_err()
            );
        }
        let mut almost = target(f64::from_bits(fps.to_bits() + 1));
        almost
            .apply_mov_placement(MovPlacement::new(&movie, "a", 0, 0, None, true).unwrap())
            .unwrap();
        assert!(almost.audio.is_none());

        let still = source(1, true)
            .render_mov(AnimationOptions::default(), 90, true)
            .unwrap();
        assert!(MovPlacement::new(&still, "still", 0, 0, None, false).is_err());
        let mut doc = target(fps);
        doc.apply_mov_placement(MovPlacement::new(&still, "still", 1, 0, None, true).unwrap())
            .unwrap();
        assert_eq!(
            doc.inspect()["layers"][1]["span"],
            json!({"start":1,"end":2})
        );
        assert!(
            doc.inspect()["layers"][1]["raster"]
                .get("sequence")
                .is_none()
        );
        assert!(doc.audio.is_none());

        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&40_u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for number in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&number.to_le_bytes());
        }
        wav.extend_from_slice(b"data\x04\0\0\0\0\0\0\0");
        doc.apply_wav(WavPlacement::new(&wav, "cue", 0).unwrap())
            .unwrap();
        let error = doc
            .clone()
            .apply_mov_placement(MovPlacement::new(&movie, "a", 0, 0, None, false).unwrap())
            .unwrap_err();
        assert!(error.contains("sample rate"));
        let before = doc.inspect()["audio"].clone();
        doc.apply_mov_placement(MovPlacement::new(&movie, "a", 0, 0, None, true).unwrap())
            .unwrap();
        assert_eq!(doc.inspect()["audio"], before);
    }
}
