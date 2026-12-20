use std::collections::{BTreeMap, BTreeSet};

use super::{Camera, Cut, Document, Grade, LayerSpan, Sequence, decode_rgba, digest, encode_image};
use crate::{Layer, MAX_DISPLAY_NAME_BYTES, raster::Assets, timeline::saved_tracks::TrackKind};

const MAX_BAKE_PIXELS: u64 = 24_000_000;
const MAX_BAKE_BYTES: usize = 12 * 1024 * 1024;

type GradeKey = ([u64; 3], [u64; 3]);

struct Segment<'a> {
    id: String,
    name: String,
    span: LayerSpan,
    source_in: usize,
    source_out: usize,
    camera: &'a Camera,
    cut: &'a Cut,
    sequence: &'a Sequence,
}

impl<'a> Segment<'a> {
    fn bake_key(&self) -> Option<(&'a str, GradeKey)> {
        if self.camera.grade.is_neutral() && self.cut.grade.is_neutral() {
            return None;
        }
        Some((
            &self.camera.layer,
            (grade_key(self.camera.grade), grade_key(self.cut.grade)),
        ))
    }
}

struct FlattenPlan<'a> {
    output: &'a Layer,
    audio: Option<&'a str>,
    segments: Vec<Segment<'a>>,
    bakes: BTreeMap<(&'a str, GradeKey), Bake>,
    pixels: u64,
}

struct Bake {
    source_frames: usize,
    used: BTreeSet<usize>,
}

fn grade_key(grade: Grade) -> [u64; 3] {
    [grade.exposure, grade.contrast, grade.saturation]
        .map(|value| if value == 0.0 { 0 } else { value.to_bits() })
}

fn clip_name(camera: &str, number: usize) -> String {
    let prefix = format!("Cut {number} · ");
    let limit = camera.floor_char_boundary(MAX_DISPLAY_NAME_BYTES - prefix.len());
    format!("{prefix}{}", &camera[..limit])
}

impl Document {
    fn plan_multicam_flatten(&self) -> Result<FlattenPlan<'_>, String> {
        self.validate_multicam()?;
        let (project, output, span) = self.multicam_program()?;
        self.unlocked_index(&project.id)?;
        if self.has_linked_audio(&project.id)
            || self.expressions.contains_key(&project.id)
            || self.motion_scene.is_some()
            || self.draw_perspective.is_some()
            || !self.layer_comps.is_empty()
            || self.interactions.iter().any(|item| {
                item.id == project.id
                    || item.target.as_deref() == Some(&project.id)
                    || item.else_target.as_deref() == Some(&project.id)
            })
        {
            return Err("Flatten requires a program without linked sound, expressions, motion-scene, perspective, layer-comp or interaction dependencies. Independent recorder sound is supported.".into());
        }

        let mut reserved: BTreeSet<_> = self
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        let id_stem: String = output.id.chars().take(64).collect();
        let mut segments = Vec::with_capacity(project.cuts.len());
        let mut bakes = BTreeMap::new();
        for (index, cut) in project.cuts.iter().enumerate() {
            let camera = project.camera(&cut.angle)?;
            let (_, _, sequence) = self.multicam_source(&cut.angle)?;
            if sequence.retime.is_some() {
                return Err(format!(
                    "Flatten cannot preserve the original trim handles on retimed camera {:?}",
                    camera.name
                ));
            }
            let out_span = LayerSpan {
                start: cut.frame,
                end: project
                    .cuts
                    .get(index + 1)
                    .map_or(span.end, |next| next.frame),
            };
            let source_index = |frame: u32| {
                usize::try_from(i64::from(camera.offset) + i64::from(frame - span.start))
                    .map_err(|_| "camera source range has a negative frame".to_owned())
            };
            let source_in = source_index(out_span.start)?;
            let source_out = source_index(out_span.end)?;
            let id = if index == 0 {
                output.id.clone()
            } else {
                let base = format!("{id_stem}-cut-{}", index + 1);
                let mut id = base.clone();
                let mut suffix = 2;
                while !reserved.insert(id.clone()) {
                    id = format!("{base}-{suffix}");
                    suffix += 1;
                }
                id
            };
            segments.push(Segment {
                id,
                name: clip_name(&camera.name, index + 1),
                span: out_span,
                source_in,
                source_out,
                camera,
                cut,
                sequence,
            });
        }
        let frame_pixels = output
            .raster
            .as_ref()
            .expect("validated program raster")
            .pixels();
        let mut pixels = 0;
        for segment in &segments {
            if let Some(key) = segment.bake_key() {
                let bake = bakes.entry(key).or_insert_with(|| {
                    let source_frames = segment.sequence.frames.len();
                    pixels += source_frames as u64 * frame_pixels;
                    Bake {
                        source_frames,
                        used: BTreeSet::new(),
                    }
                });
                if pixels > MAX_BAKE_PIXELS {
                    return Err(format!(
                        "Flatten would grade more than {MAX_BAKE_PIXELS} source pixels including trim handles. Shorten the sources or remove grades."
                    ));
                }
                bake.used.extend(segment.source_in..segment.source_out);
            }
        }
        Ok(FlattenPlan {
            output,
            audio: project.audio.as_deref(),
            segments,
            bakes,
            pixels,
        })
    }

    /// Reviews native clip ranges, source offsets and all grade-baking work without writing.
    pub fn preview_multicam_flatten(&self) -> Result<serde_json::Value, String> {
        let plan = self.plan_multicam_flatten()?;
        let segments: Vec<_> = plan.segments.iter().map(|segment| serde_json::json!({
            "id":segment.id, "name":segment.name, "start":segment.span.start, "end":segment.span.end,
            "angle":segment.camera.layer, "source_in":segment.source_in, "source_out":segment.source_out,
            "source_frames":segment.sequence.frames.len(), "baked_grade":segment.bake_key().is_some(),
        })).collect();
        let bakes: Vec<_> = plan.bakes.iter().map(|((angle,_), bake)| serde_json::json!({
            "angle":angle, "source_frames":bake.source_frames, "used_source_frames":bake.used.len(),
            "handle_frames":bake.source_frames-bake.used.len(),
        })).collect();
        let frame_work = plan
            .bakes
            .values()
            .map(|bake| bake.source_frames)
            .sum::<usize>();
        let handles = plan
            .bakes
            .values()
            .map(|bake| bake.source_frames - bake.used.len())
            .sum::<usize>();
        Ok(serde_json::json!({
            "program":plan.output.id, "name":plan.output.name, "audio":plan.audio,
            "label":plan.output.editorial_label, "clips":segments, "grade_bakes":bakes,
            "baked_frames":frame_work,"baked_handle_frames":handles,"baked_pixels":plan.pixels,
            "max_new_png_bytes":MAX_BAKE_BYTES,"retains_original_angles":true,
            "bake_policy":"Grade full source ranges including handles. Identical PNG bytes are shared. Original angles stay hidden.",
        }))
    }

    pub(crate) fn flatten_multicam(
        &mut self,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        let plan = self.plan_multicam_flatten()?;
        let index = self.layer_index(&plan.output.id)?;
        let mut clips = Vec::with_capacity(plan.segments.len());
        let mut prepared: BTreeMap<_, std::sync::Arc<Vec<String>>> = BTreeMap::new();
        let mut graded_frames = BTreeMap::new();
        let mut new_assets = Assets::default();
        let mut bytes = 0;
        for segment in &plan.segments {
            if cancelled() {
                return Err("Multicam flatten cancelled".into());
            }
            let mut layer = plan.output.clone();
            layer.id = segment.id.clone();
            layer.name = Some(segment.name.clone());
            layer.span = Some(segment.span);
            let mut sequence = segment.sequence.clone();
            sequence.start = i64::from(segment.span.start) - segment.source_in as i64;
            if let Some(key) = segment.bake_key() {
                let shared = match prepared.entry(key) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.get().clone(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let mut frames = Vec::with_capacity(sequence.frames.len());
                        for asset in segment.sequence.frames.iter() {
                            if cancelled() {
                                return Err("Multicam flatten cancelled".into());
                            }
                            let cache_key = (asset.as_str(), key.1);
                            let result = if let Some(id) = graded_frames.get(&cache_key) {
                                String::clone(id)
                            } else {
                                let png = self
                                    .asset_png(asset)
                                    .ok_or("missing multicam source frame")?;
                                let (width, height, mut pixels) = decode_rgba(png, true)?;
                                segment.camera.grade.apply(&mut pixels);
                                segment.cut.grade.apply(&mut pixels);
                                let image = encode_image(width, height, pixels)?;
                                let id = digest(&image.png);
                                if self.assets.image(&id).is_none()
                                    && new_assets.image(&id).is_none()
                                {
                                    bytes += image.png.len();
                                    if bytes > MAX_BAKE_BYTES {
                                        return Err(format!(
                                            "Flatten would embed more than {} MiB of graded PNGs",
                                            MAX_BAKE_BYTES / (1024 * 1024)
                                        ));
                                    }
                                    new_assets.insert_footage(id.clone(), image);
                                }
                                graded_frames.insert(cache_key, id.clone());
                                id
                            };
                            frames.push(result);
                        }
                        entry.insert(std::sync::Arc::new(frames)).clone()
                    }
                };
                sequence.frames = shared;
            }
            let raster = layer.raster.as_mut().expect("validated program raster");
            // A stored raster always references the first source frame.
            // The signed sequence start carries the edit's in point.
            raster.asset = sequence.frames[0].clone();
            raster.sampled_frame = None;
            raster.sequence = Some(sequence);
            clips.push(layer);
        }
        let mut assets = self.assets.clone();
        assets.merge(&new_assets);
        if !assets.within_limits() {
            return Err("Flatten would exceed the shared embedded raster asset budget".into());
        }
        let original = plan.output.id.clone();
        for layer in clips.iter().skip(1) {
            self.inherit_saved_track(TrackKind::Video, &original, &layer.id);
        }
        self.layers.splice(index..=index, clips);
        self.assets = assets;
        self.multicam = None;
        self.multicam_frame = None;
        Ok(())
    }
}
