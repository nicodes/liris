use std::{fmt, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::{
    Assets, Image, Raster, decode_pixels, digest, encode_image, jpeg::normalized_mov_jpeg,
    open_png, pixel_count, validate_dimensions,
};
use crate::{Document, timeline::LayerSpan, valid_layer_id};

/// Shortest accepted PNG sequence.
pub const SEQUENCE_MIN_FRAMES: usize = 2;
/// Maximum number of input frame files.
pub const SEQUENCE_MAX_FRAMES: usize = 1024;
/// Maximum compressed input and normalized unique asset bytes per placement.
pub const SEQUENCE_MAX_BYTES: usize = 16 * 1024 * 1024;
/// Maximum decoded pixels across every input frame. Playback speed does not change them.
pub const SEQUENCE_MAX_PIXELS: u64 = 240_000_000;
const MAX_NAME_BYTES: usize = 512;
mod retime;
pub(crate) use retime::{DurationPolicy, Retime};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sequence {
    pub(crate) start: i64,
    #[serde(
        serialize_with = "serialize_frames",
        deserialize_with = "deserialize_frames"
    )]
    pub(crate) frames: Arc<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retime: Option<Retime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) frame_hold: Option<u32>,
}

fn serialize_frames<S: Serializer>(frames: &[String], serializer: S) -> Result<S::Ok, S::Error> {
    frames.serialize(serializer)
}

fn deserialize_frames<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<Vec<String>>, D::Error> {
    struct Frames;
    impl<'de> de::Visitor<'de> for Frames {
        type Value = Arc<Vec<String>>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "an array of up to {SEQUENCE_MAX_FRAMES} PNG frame digests"
            )
        }

        fn visit_seq<A: de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> Result<Self::Value, A::Error> {
            let mut values = Vec::new();
            while let Some(digest) = sequence.next_element()? {
                if values.len() == SEQUENCE_MAX_FRAMES {
                    return Err(de::Error::custom("too many PNG sequence frame digests"));
                }
                values.push(digest);
            }
            Ok(Arc::new(values))
        }
    }
    deserializer.deserialize_seq(Frames)
}

/// Refuses more pixels than a project can hold, and says what fits.
pub(crate) fn check_pixels((width, height): (u32, u32), frames: usize) -> Result<(), String> {
    let pixels = pixel_count(width, height);
    if pixels * frames as u64 <= SEQUENCE_MAX_PIXELS {
        return Ok(());
    }
    Err(format!(
        "{frames} pictures of {width}x{height} have {} pixels. A clip in the project can have {SEQUENCE_MAX_PIXELS}, which is {} pictures of this size. For a longer film, link the file with liris video place-recording",
        pixels * frames as u64,
        SEQUENCE_MAX_PIXELS / pixels.max(1)
    ))
}

impl Sequence {
    pub(super) fn validate_map(&self) -> Result<(), String> {
        let limits = usize::from(self.retime.is_none()) + 1..=SEQUENCE_MAX_FRAMES;
        if !limits.contains(&self.frames.len()) {
            return Err("invalid PNG sequence frame count".into());
        }
        if self
            .frame_hold
            .is_some_and(|ordinal| self.retime.is_some() || ordinal as usize >= self.frames.len())
        {
            return Err("invalid stored frame hold mapping".into());
        }
        if let Some(retime) = &self.retime {
            retime.validate(&self.frames)?;
        }
        Ok(())
    }

    pub(super) fn references(&self) -> impl Iterator<Item = &str> {
        self.frames
            .iter()
            .map(String::as_str)
            .chain(self.retime.iter().flat_map(Retime::references))
    }

    pub(super) fn within_pixel_limit(&self, frame_pixels: u64) -> bool {
        let stored = self
            .retime
            .as_ref()
            .map_or(self.frames.len(), Retime::source_frames);
        frame_pixels * stored as u64 <= SEQUENCE_MAX_PIXELS
    }

    pub(crate) fn bounds(&self) -> Result<(i64, i64), String> {
        let end = self
            .start
            .checked_add(self.frames.len() as i64)
            .ok_or("sequence source range overflows")?;
        Ok((self.start, end))
    }

    pub(crate) fn contains(&self, span: LayerSpan) -> Result<(), String> {
        let (start, end) = self.bounds()?;
        if i64::from(span.start) < start || i64::from(span.end) > end {
            return Err("layer span exceeds the PNG sequence source range".into());
        }
        Ok(())
    }

    pub(crate) fn original_frames(&self) -> &[String] {
        self.retime
            .as_ref()
            .map_or(self.frames.as_slice(), Retime::original_frames)
    }

    pub(crate) fn source_ordinal_at(&self, frame: u32) -> Option<usize> {
        let output = self.index_at(frame)?;
        if self.frame_hold.is_some() {
            return Some(self.picture_ordinal_at_output(output));
        }
        Some(
            self.retime
                .as_ref()
                .map_or(output, |retime| retime.source_ordinal(output as u32)),
        )
    }

    pub(crate) fn picture_ordinal_at_output(&self, output: usize) -> usize {
        self.frame_hold.map_or(output, |source| source as usize)
    }

    pub(crate) fn index_at(&self, frame: u32) -> Option<usize> {
        let index = usize::try_from(i64::from(frame).checked_sub(self.start)?).ok()?;
        (index < self.frames.len()).then_some(index)
    }
}

/// An independently prepared PNG sequence placement.
pub struct SequencePlacement {
    id: String,
    x: f64,
    y: f64,
    span: LayerSpan,
    raster: Raster,
    assets: Assets,
}

impl SequencePlacement {
    pub(crate) fn new(
        frames: &[(String, Vec<u8>)],
        id: &str,
        start: u32,
        x: f64,
        y: f64,
    ) -> Result<Self, String> {
        if !valid_layer_id(id) || !x.is_finite() || !y.is_finite() {
            return Err(
                "PNG sequence placement requires a valid layer ID and finite origin".into(),
            );
        }
        if !(SEQUENCE_MIN_FRAMES..=SEQUENCE_MAX_FRAMES).contains(&frames.len()) {
            return Err(format!(
                "PNG sequence requires {SEQUENCE_MIN_FRAMES} to {SEQUENCE_MAX_FRAMES} frames"
            ));
        }
        start
            .checked_add(frames.len() as u32)
            .ok_or("PNG sequence span overflows")?;
        let mut ordered = Vec::with_capacity(frames.len());
        let mut prefix = None;
        let mut input_bytes: usize = 0;
        for (name, bytes) in frames {
            input_bytes = input_bytes
                .checked_add(bytes.len())
                .ok_or("PNG sequence byte count overflow")?;
            if input_bytes > SEQUENCE_MAX_BYTES {
                return Err("PNG sequence exceeds 16 MiB of input".into());
            }
            let (stem, number) = frame_number(name)?;
            if *prefix.get_or_insert(stem) != stem {
                return Err("PNG sequence frame names must share a prefix".into());
            }
            ordered.push((number, name, bytes));
        }
        ordered.sort_unstable_by_key(|&(number, _, _)| number);
        if ordered
            .windows(2)
            .any(|pair| pair[0].0.checked_add(1) != Some(pair[1].0))
        {
            return Err("PNG sequence frame numbers must be consecutive without duplicates".into());
        }

        let mut assets = Assets::default();
        let mut digests = Vec::with_capacity(ordered.len());
        let mut expected = None;
        let mut normalized_bytes = 0;
        for (_, name, bytes) in ordered {
            let reader = open_png(bytes, false)
                .map_err(|error| format!("sequence frame {name:?}: {error}"))?;
            let dimensions = (reader.info().width, reader.info().height);
            if *expected.get_or_insert(dimensions) != dimensions {
                return Err(format!(
                    "sequence frame {name:?} does not match the dimensions of frame zero"
                ));
            }
            let (width, height) = dimensions;
            check_pixels((width, height), frames.len())?;
            if x + f64::from(width) <= x || y + f64::from(height) <= y {
                return Err("PNG sequence placement exceeds the coordinate precision".into());
            }
            let image = decode_pixels(reader)
                .and_then(|(w, h, rgba)| encode_image(w, h, rgba))
                .map_err(|error| format!("sequence frame {name:?}: {error}"))?;
            digests.push(pack_frame(&mut assets, &mut normalized_bytes, image)?);
        }
        let dimensions = expected.expect("validated nonempty sequence");
        Self::finish(id, (x, y), start, dimensions, digests, assets)
    }

    pub(crate) fn from_mov(
        frames: &[&[u8]],
        id: &str,
        dimensions: (u32, u32),
    ) -> Result<Self, String> {
        if !valid_layer_id(id) {
            return Err(format!("invalid movie layer ID {id:?}"));
        }
        if !(1..=SEQUENCE_MAX_FRAMES).contains(&frames.len()) {
            return Err(format!(
                "MOV requires 1 to {SEQUENCE_MAX_FRAMES} video frames"
            ));
        }
        validate_dimensions(dimensions.0, dimensions.1)?;
        check_pixels(dimensions, frames.len())?;
        let mut assets = Assets::default();
        let mut normalized_bytes = 0;
        let mut digests = Vec::with_capacity(frames.len());
        for (index, jpeg) in frames.iter().enumerate() {
            let image = normalized_mov_jpeg(jpeg, dimensions)
                .map_err(|error| format!("MOV frame {index}: {error}"))?;
            digests.push(pack_frame(&mut assets, &mut normalized_bytes, image)?);
        }
        Self::finish(id, (0.0, 0.0), 0, dimensions, digests, assets)
    }

    pub(crate) fn from_decoded_movie(
        reader: &mut impl std::io::Read,
        id: &str,
        (width, height): (u32, u32),
        count: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, String> {
        if !valid_layer_id(id) || !(1..=SEQUENCE_MAX_FRAMES as u32).contains(&count) {
            return Err(format!(
                "decoded movie requires a valid layer ID and 1 to {SEQUENCE_MAX_FRAMES} frames"
            ));
        }
        validate_dimensions(width, height)?;
        let pixels = pixel_count(width, height);
        check_pixels((width, height), count as usize)?;
        let mut assets = Assets::default();
        let mut bytes = 0;
        let mut digests = Vec::with_capacity(count as usize);
        for index in 0..count {
            if cancelled() {
                return Err("compressed movie import cancelled".into());
            }
            let mut rgba = vec![0; pixels as usize * 4];
            reader
                .read_exact(&mut rgba)
                .map_err(|error| format!("cannot read decoded movie frame {index}: {error}"))?;
            let image = encode_image(width, height, rgba)?;
            digests.push(pack_frame(&mut assets, &mut bytes, image)?);
        }
        Self::finish(id, (0.0, 0.0), 0, (width, height), digests, assets)
    }

    fn finish(
        id: &str,
        (x, y): (f64, f64),
        start: u32,
        (width, height): (u32, u32),
        digests: Vec<String>,
        mut assets: Assets,
    ) -> Result<Self, String> {
        let end = start
            .checked_add(digests.len() as u32)
            .ok_or("sequence span overflows")?;
        if digests.len() == 1 {
            assets.1.insert(digests[0].clone());
        }
        let raster = Raster {
            asset: digests[0].clone(),
            original: None,
            mask: None,
            width,
            height,
            sequence: (digests.len() > 1).then(|| Sequence {
                start: i64::from(start),
                frames: Arc::new(digests),
                retime: None,
                frame_hold: None,
            }),
            footage: None,
            sampled_frame: None,
            smart: None,
        };
        Ok(Self {
            id: id.into(),
            x,
            y,
            span: LayerSpan { start, end },
            raster,
            assets,
        })
    }
}

fn pack_frame(
    assets: &mut Assets,
    normalized_bytes: &mut usize,
    image: Image,
) -> Result<String, String> {
    let key = digest(&image.png);
    if !assets.0.contains_key(&key) {
        *normalized_bytes += image.png.len();
        if *normalized_bytes > SEQUENCE_MAX_BYTES {
            return Err("normalized PNG sequence exceeds 16 MiB of unique assets".into());
        }
        assets.insert_footage(key.clone(), image);
    }
    Ok(key)
}

fn frame_number(name: &str) -> Result<(&str, u64), String> {
    let error = || {
        format!(
            "invalid PNG sequence frame name {name:?}; expected a basename ending in decimal digits and .png"
        )
    };
    if name.len() > MAX_NAME_BYTES {
        return Err("PNG sequence frame name exceeds 512 bytes".into());
    }
    if name.contains(['/', '\\']) || name.chars().any(char::is_control) {
        return Err(error());
    }
    let (stem, extension) = name.rsplit_once('.').ok_or_else(error)?;
    if !extension.eq_ignore_ascii_case("png") {
        return Err(error());
    }
    let digits = stem
        .as_bytes()
        .iter()
        .rev()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 {
        return Err(error());
    }
    let (prefix, digits) = stem.split_at(stem.len() - digits);
    let number = digits.parse().map_err(|_| error())?;
    Ok((prefix, number))
}

impl Document {
    pub(crate) fn apply_sequence(&mut self, placement: SequencePlacement) -> Result<(), String> {
        let SequencePlacement {
            id,
            x,
            y,
            span,
            raster,
            assets,
        } = placement;
        span.validate(self.require_timeline()?)?;
        let mut layer = raster.into_layer(id.clone(), x, y);
        layer.span = Some(span);
        self.append(layer)?;
        self.assets.merge(&assets);
        if !self.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
        }
        self.selection = Some(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use resvg::tiny_skia::Pixmap;
    use serde_json::json;

    use super::*;
    use crate::{AnimationOptions, png_render::encode_png};

    fn solid(color: [u8; 4], width: u32) -> Vec<u8> {
        encode_png(width, 1, color.repeat(width as usize)).unwrap()
    }

    fn frames() -> Vec<(String, Vec<u8>)> {
        let red = solid([255, 0, 0, 255], 2);
        let blue = solid([0, 0, 255, 255], 2);
        vec![
            ("footage12.PNG".into(), red.clone()),
            ("footage009.png".into(), red.clone()),
            ("footage011.png".into(), blue),
            ("footage010.png".into(), red),
        ]
    }

    fn scene() -> Document {
        let mut doc = Document::new(8, 4).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":14})])
            .unwrap();
        doc.apply_sequence(SequencePlacement::new(&frames(), "take", 3, 1.0, 1.0).unwrap())
            .unwrap();
        doc
    }

    fn pixel(doc: &Document, frame: u32, x: u32, y: u32) -> [u8; 4] {
        let sampled = doc.at_frame(frame).unwrap();
        let png = sampled.render_png(None, 1, None).unwrap();
        let image = Pixmap::decode_png(&png).unwrap();
        let pixel = image.pixel(x, y).unwrap();
        [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
    }

    const CLEAR: [u8; 4] = [0, 0, 0, 0];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn long_sequence_distinct_and_repeated_frames_obey_role_budgets() {
        let mut doc = Document::new(8, 4).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":30,"frames":2000})])
            .unwrap();
        let unique: Vec<_> = (0..900_u16)
            .map(|index| {
                let [low, high] = index.to_le_bytes();
                (
                    format!("beacon{index:04}.png"),
                    solid([low, high, 208, 255], 2),
                )
            })
            .collect();
        let repeated: Vec<_> = (0..1024)
            .map(|index| (format!("hold{index:04}.png"), unique[index % 3].1.clone()))
            .collect();
        doc.apply_sequence(SequencePlacement::new(&unique, "beacon", 0, 0.0, 0.0).unwrap())
            .unwrap();
        doc.apply_sequence(SequencePlacement::new(&repeated, "hold", 900, 0.0, 0.0).unwrap())
            .unwrap();
        assert_eq!(doc.assets.0.len(), 900);
        assert!(doc.assets.1.is_empty());
        assert_eq!(pixel(&doc, 899, 0, 0), [131, 3, 208, 255]);
        assert_eq!(pixel(&doc, 1923, 0, 0), [0, 0, 208, 255]);
        for index in 0..128_u8 {
            let data = solid([index, 0, 75, 255], 2);
            doc.apply_raster(
                crate::raster::Placement::new(&data, &format!("still{index}"), 0.0, 0.0).unwrap(),
            )
            .unwrap();
        }
        let image = solid([190, 0, 75, 255], 2);
        assert!(
            doc.apply_raster(crate::raster::Placement::new(&image, "extra", 0.0, 0.0).unwrap())
                .is_err()
        );
    }

    #[test]
    fn long_sequence_rejects_count_input_bytes_pixels_dimensions_and_retime_overflow() {
        let tiny = solid([0, 0, 0, 255], 2);
        let repeated = |count, frame: &[u8]| {
            (0..count)
                .map(|index| (format!("frame{index:04}.png"), frame.to_vec()))
                .collect::<Vec<_>>()
        };
        let too_many = repeated(SEQUENCE_MAX_FRAMES + 1, &tiny);
        assert!(
            SequencePlacement::new(&too_many, "ink", 0, 0.0, 0.0)
                .err()
                .unwrap()
                .contains("1024")
        );
        let oversized = vec![
            ("frame0000.png".into(), vec![0; SEQUENCE_MAX_BYTES]),
            ("frame0001.png".into(), vec![0]),
        ];
        assert!(
            SequencePlacement::new(&oversized, "ink", 0, 0.0, 0.0)
                .err()
                .unwrap()
                .contains("16 MiB")
        );
        let large = encode_png(640, 400, vec![0; 640 * 400 * 4]).unwrap();
        let error = SequencePlacement::new(&repeated(1000, &large), "ink", 0, 0.0, 0.0)
            .err()
            .unwrap();
        assert!(error.contains("256000000 pixels"), "{error}");
        assert!(error.contains("937 pictures of this size"), "{error}");
        let wide = encode_png(
            crate::PNG_MAX_DIMENSION + 1,
            1,
            vec![0; (crate::PNG_MAX_DIMENSION as usize + 1) * 4],
        )
        .unwrap();
        assert!(SequencePlacement::new(&repeated(2, &wide), "ink", 0, 0.0, 0.0).is_err());

        let mut doc = Document::new(8, 4).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":30,"frames":1200})])
            .unwrap();
        doc.apply_sequence(
            SequencePlacement::new(&repeated(900, &tiny), "ink", 0, 0.0, 0.0).unwrap(),
        )
        .unwrap();
        let before = doc.inspect();
        assert!(
            doc.edit(&[json!({"op":"retime_clip","id":"ink","rate":50.0,"ripple":true})])
                .unwrap_err()
                .contains("1024")
        );
        assert_eq!(doc.inspect(), before);
        assert!(
            doc.edit(&[json!({"op":"set_span","id":"ink","start":899,"end":901})])
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn sorts_numbered_frames_samples_pixels_and_deduplicates() {
        let doc = scene();
        let state = doc.inspect();
        let raster = &state["layers"][0]["raster"];
        let digests = raster["sequence"]["frames"].as_array().unwrap();
        assert_eq!(state["selection"], "take");
        assert_eq!(state["layers"][0]["span"], json!({"start":3,"end":7}));
        assert_eq!(raster["sequence"]["start"], 3);
        assert_eq!(raster["asset"], digests[0]);
        assert!(raster.get("frame_asset").is_none());
        assert_eq!(digests[0], digests[1]);
        assert_eq!(digests[0], digests[3]);
        assert_ne!(digests[0], digests[2]);
        assert_eq!(doc.assets.0.len(), 2);
        for (frame, expected) in [
            (2, CLEAR),
            (3, RED),
            (4, RED),
            (5, BLUE),
            (6, RED),
            (7, CLEAR),
        ] {
            assert_eq!(pixel(&doc, frame, 1, 1), expected);
        }
        let frame = doc.sample_frame(5).unwrap();
        assert_eq!(frame["layers"][0]["raster"]["asset"], digests[0]);
        assert_eq!(frame["layers"][0]["raster"]["frame_asset"], digests[2]);
        let still = Pixmap::decode_png(&doc.render_png(None, 1, None).unwrap()).unwrap();
        assert_eq!(still.pixel(1, 1).unwrap().red(), 255);
        assert!(doc.asset_png(digests[2].as_str().unwrap()).is_some());
    }

    #[test]
    fn trims_moves_splits_and_restores_source_without_losing_frames_or_keys() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_span","id":"take","start":5,"end":7}),
            json!({"op":"set_key","id":"take","frame":7,"opacity":1}),
            json!({"op":"move_span","id":"take","start":0}),
        ])
        .unwrap();
        let moved = doc.inspect();
        assert_eq!(moved["layers"][0]["span"], json!({"start":0,"end":2}));
        assert_eq!(moved["layers"][0]["raster"]["sequence"]["start"], -2);
        assert_eq!(moved["layers"][0]["keyframes"][0]["frame"], 2);
        assert_eq!(pixel(&doc, 0, 1, 1), BLUE);
        assert_eq!(pixel(&doc, 1, 1, 1), RED);
        assert!(
            doc.edit(&[json!({"op":"set_span","id":"take","start":0,"end":3})])
                .is_err()
        );
        assert_eq!(moved, doc.inspect());

        doc.edit(&[json!({"op":"split_layer","id":"take","new_id":"right","frame":1})])
            .unwrap();
        let split = doc.inspect();
        assert_eq!(split["layers"][0]["raster"], split["layers"][1]["raster"]);
        assert_eq!(
            split["layers"][0]["keyframes"],
            split["layers"][1]["keyframes"]
        );
        assert_eq!(split["layers"][1]["span"], json!({"start":1,"end":2}));
        assert_eq!(pixel(&doc, 0, 1, 1), BLUE);
        assert_eq!(pixel(&doc, 1, 1, 1), RED);
        doc.edit(&[json!({"op":"clear_span","id":"right"})])
            .unwrap();
        assert_eq!(
            doc.inspect()["layers"][1]["span"],
            json!({"start":0,"end":2})
        );
        let serialized = serde_json::to_vec(&doc.at_frame(0).unwrap()).unwrap();
        let reopened: Document = serde_json::from_slice(&serialized).unwrap();
        assert!(
            reopened.inspect()["layers"][1]["raster"]
                .get("frame_asset")
                .is_none()
        );
        assert_eq!(pixel(&reopened, 1, 1, 1), RED);
    }

    #[test]
    fn clips_sequences_and_records_frame_changes_in_apng() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"create","id":"mask","kind":"rectangle","x":1,"y":1,"width":1,"height":1}),
            json!({"op":"group","id":"group","members":["mask","take"]}),
            json!({"op":"clip","id":"group","mask":"mask"}),
            json!({"op":"set_span","id":"mask","start":4,"end":6}),
            json!({"op":"set_key","id":"take","frame":4,"opacity":1}),
            json!({"op":"set_key","id":"take","frame":5,"opacity":0.5}),
        ])
        .unwrap();
        let bytes = doc
            .render_apng(
                AnimationOptions {
                    from: Some(3),
                    to: Some(7),
                    ..Default::default()
                },
                0,
            )
            .unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let mut frame = 3;
        let count = reader.info().animation_control.unwrap().num_frames;
        for _ in 0..count {
            reader.next_frame(&mut rgba).unwrap();
            let control = reader.info().frame_control.unwrap();
            let frames = u32::from(control.delay_num) * 12 / u32::from(control.delay_den);
            for sampled in frame..frame + frames {
                let png = doc
                    .at_frame(sampled)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap();
                let mut png = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
                let mut reference = vec![0; png.output_buffer_size().unwrap()];
                png.next_frame(&mut reference).unwrap();
                assert_eq!(rgba, reference, "frame {sampled}");
            }
            frame += frames;
        }
        assert_eq!(frame, 8);
        assert_eq!(pixel(&doc, 4, 1, 1), RED);
        assert_eq!(pixel(&doc, 4, 2, 1), CLEAR);
        assert_eq!(pixel(&doc, 6, 1, 1), CLEAR);
    }

    #[test]
    fn rejects_bad_names_dimensions_and_unsupported_raster_edits() {
        let mut entries = frames();
        for name in [
            "other009.png",
            "footage8.png",
            "footage10.png",
            "footage009.jpg",
            "../footage009.png",
            "footage.png",
            "footage18446744073709551616.png",
        ] {
            entries[1].0 = name.into();
            assert!(
                SequencePlacement::new(&entries, "take", 0, 0.0, 0.0).is_err(),
                "{name}"
            );
        }
        let mut entries = frames();
        entries[2].1 = solid(BLUE, 3);
        assert!(SequencePlacement::new(&entries, "take", 0, 0.0, 0.0).is_err());
        entries[2].1 = b"bad".to_vec();
        assert!(SequencePlacement::new(&entries, "take", 0, 0.0, 0.0).is_err());
        assert!(SequencePlacement::new(&entries[..1], "take", 0, 0.0, 0.0).is_err());
        assert!(SequencePlacement::new(&frames(), "take", u32::MAX, 0.0, 0.0).is_err());
        assert!(SequencePlacement::new(&frames(), "take", 0, f64::MAX, 0.0).is_err());

        let mut doc = scene();
        let base = doc.inspect();
        for change in [
            json!({"op":"adjust","id":"take","adjustment":{"kind":"invert"}}),
            json!({"op":"paint","id":"take","points":[[1,0]]}),
            json!({"op":"clone","id":"take","points":[[1,0]],"offset":[0,0]}),
        ] {
            assert!(doc.edit(&[change]).unwrap_err().contains("sequence"));
            assert_eq!(doc.inspect(), base);
        }
        assert!(doc.export_ora().unwrap_err().contains("sequence"));
    }

    #[test]
    fn verifies_persisted_sequence_span_and_asset_integrity() {
        let doc = scene();
        let native = serde_json::to_value(doc).unwrap();
        let mut invalid = native.clone();
        invalid["layers"][0].as_object_mut().unwrap().remove("span");
        assert!(serde_json::from_value::<Document>(invalid).is_err());
        for invalid_sequence in [
            json!({"start":i64::MAX,"frames":native["layers"][0]["raster"]["sequence"]["frames"]}),
            json!({"start":0,"frames":native["layers"][0]["raster"]["sequence"]["frames"]}),
            json!({"start":3,"frames":[native["layers"][0]["raster"]["asset"],"b".repeat(64)]}),
            json!(null),
        ] {
            let mut invalid = native.clone();
            invalid["layers"][0]["raster"]["sequence"] = invalid_sequence;
            assert!(serde_json::from_value::<Document>(invalid).is_err());
        }
    }
}
