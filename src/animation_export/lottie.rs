//! Self-contained Lottie export using editable vectors or rendered frames.

mod vector;

use std::{collections::HashMap, io::Write};

use base64::{display::Base64Display, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    AnimationExport, AnimationOptions, AnimationPlan, Document, LimitedOutput, MAX_FILE_BYTES,
};

/// Maximum encoded size of a self-contained Lottie JSON file.
pub const LOTTIE_MAX_BYTES: u64 = MAX_FILE_BYTES;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LottieMode {
    #[default]
    Vector,
    Frames,
}

impl Document {
    /// Renders a silent, self-contained Lottie animation.
    pub fn render_lottie(
        &self,
        options: AnimationOptions<'_>,
        mode: LottieMode,
    ) -> Result<Vec<u8>, String> {
        self.lottie_export(options, mode, || false)
            .map(|(bytes, _)| bytes)
    }

    /// Renders Lottie JSON, checking cancellation while rendering and packing the animation.
    pub fn render_lottie_cancellable(
        &self,
        options: AnimationOptions<'_>,
        mode: LottieMode,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.lottie_export(options, mode, cancelled)
            .map(|(bytes, _)| bytes)
    }

    pub(crate) fn lottie_export(
        &self,
        options: AnimationOptions<'_>,
        mode: LottieMode,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        check(&mut cancelled)?;
        let mut plan = AnimationPlan::new(self, options)?;
        let mut summary = plan.summary;
        let mut output = LimitedOutput::new(LOTTIE_MAX_BYTES, "Lottie JSON");
        let names = json!({"v":"5.12.2","nm":"Liris","fr":summary.fps,"ip":0,"op":summary.frames,
            "w":summary.width,"h":summary.height,"ddd":0});
        let header = serde_json::to_string(&names).map_err(json_error)?;
        write!(output, "{},\"assets\":[", header.trim_end_matches('}')).map_err(write_error)?;
        match mode {
            LottieMode::Vector => {
                self.require_no_adjustment_exchange("Editable Lottie")?;
                if self.has_draw_envelopes() {
                    return Err("Editable Lottie requires expanding Draw envelopes. Use frames mode to keep the rendered distortion.".into());
                }
                self.require_no_multicam_exchange()?;
                self.require_no_motion_exchange()?;
                self.require_picture_track_exchange("Lottie")?;
                self.require_no_expression_exchange()?;
                if self.has_symbol_instances() {
                    return Err(
                        "Editable Lottie does not support symbol instances; use frames mode".into(),
                    );
                }
                self.require_flattenable_export()?;
                vector::write_scene(self, options, summary, &mut output, &mut cancelled)?;
            }
            LottieMode::Frames => write_frames(self, &mut plan, &mut output, &mut cancelled)?,
        }
        writeln!(output, "]}}").map_err(write_error)?;
        check(&mut cancelled)?;
        summary.bytes = output.bytes.len() as u64;
        Ok((output.bytes, summary))
    }
}

struct FrameRun {
    asset: usize,
    start: u32,
    end: u32,
}

fn write_frames(
    document: &Document,
    plan: &mut AnimationPlan<'_>,
    output: &mut LimitedOutput,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let s = plan.summary;
    let mut assets = HashMap::<[u8; 32], usize>::new();
    let mut runs: Vec<FrameRun> = Vec::new();
    for frame in s.from..=s.to {
        check(cancelled)?;
        let pixels = plan.frame_pixels(document, frame)?;
        let png = crate::png_render::encode_png(s.width, s.height, pixels)?;
        check(cancelled)?;
        let digest = Sha256::digest(&png).into();
        let id = if let Some(&id) = assets.get(&digest) {
            id
        } else {
            let id = assets.len();
            if id != 0 {
                write!(output, ",").map_err(write_error)?;
            }
            write!(output,"{{\"id\":\"image_{id}\",\"w\":{},\"h\":{},\"u\":\"\",\"p\":\"data:image/png;base64,{}\",\"e\":1}}",
                s.width,s.height,Base64Display::new(&png,&STANDARD)).map_err(write_error)?;
            assets.insert(digest, id);
            id
        };
        let start = frame - s.from;
        if let Some(previous) = runs.last_mut().filter(|run| run.asset == id) {
            previous.end = start + 1;
        } else {
            runs.push(FrameRun {
                asset: id,
                start,
                end: start + 1,
            });
        }
    }
    write!(output, "],\"layers\":[").map_err(write_error)?;
    let mut layers = Layers::new(output);
    for (index, run) in runs.into_iter().enumerate() {
        check(cancelled)?;
        layers.write(&json!({
            "ddd":0,"ind":index+1,"ty":2,"nm":format!("Frame {}",s.from+run.start+1),
            "refId":format!("image_{}",run.asset),"sr":1,"ks":fixed_transform([0.0;3],[100.0,100.0,100.0],0.0),
            "ao":0,"ip":run.start,"op":run.end,"st":0,"bm":0
        }))?;
    }
    Ok(())
}

struct Layers<'a> {
    output: &'a mut LimitedOutput,
    first: bool,
}

impl<'a> Layers<'a> {
    fn new(output: &'a mut LimitedOutput) -> Self {
        Self {
            output,
            first: true,
        }
    }
    fn write(&mut self, layer: &Value) -> Result<(), String> {
        if !self.first {
            write!(self.output, ",").map_err(write_error)?;
        }
        self.first = false;
        serde_json::to_writer(&mut self.output, layer).map_err(json_error)
    }
}

fn fixed_transform(position: [f64; 3], scale: [f64; 3], rotation: f64) -> Value {
    json!({"o":{"a":0,"k":100},"r":{"a":0,"k":rotation},"p":{"a":0,"k":position},"a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":scale}})
}

fn check(check: &mut impl FnMut() -> bool) -> Result<(), String> {
    if check() {
        Err("Lottie export cancelled".into())
    } else {
        Ok(())
    }
}

fn write_error(error: std::io::Error) -> String {
    format!("cannot write Lottie JSON: {error}")
}
fn json_error(error: serde_json::Error) -> String {
    format!("cannot encode Lottie JSON: {error}")
}

#[cfg(test)]
mod tests;
