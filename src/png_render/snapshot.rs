//! Portable, read-only Video frame references and pixel comparisons.
use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{encode_png, frame_sample::VideoFrameSample};
use crate::{Artboard, Document};

const MAX_PNG: usize = 9 * 1024 * 1024;
pub const VIDEO_SNAPSHOT_MAX_BYTES: usize = MAX_PNG.div_ceil(3) * 4 + 4096;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    revision: u64,
    frame: u32,
    board: String,
    board_size: [f64; 2],
    board_origin: [f64; 2],
    view_size: [u32; 2],
    scale: f64,
}

impl Frame {
    fn describe(sample: &VideoFrameSample, revision: u64, frame: u32) -> Self {
        Self {
            revision,
            frame,
            board: sample.board.id.clone(),
            board_size: [sample.board.width, sample.board.height],
            board_origin: [sample.board.x, sample.board.y],
            view_size: sample.size,
            scale: sample.scale,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let [w, h] = self.view_size;
        if !Artboard::is_valid_id(&self.board)
            || !(1..=1920).contains(&w)
            || !(1..=1080).contains(&h)
            || !self
                .board_size
                .iter()
                .all(|value| value.is_finite() && *value > 0.0)
            || !self.board_origin.iter().all(|value| value.is_finite())
            || !self.scale.is_finite()
            || self.scale <= 0.0
            || self.scale > 1.0
        {
            return Err("Invalid frame snapshot dimensions, board or scale".into());
        }
        let [bw, bh] = self.board_size;
        let scale = 1.0_f64
            .min(super::frame_sample::MAX_WIDTH / bw)
            .min(super::frame_sample::MAX_HEIGHT / bh);
        if scale != self.scale
            || super::scaled_dimension(bw, scale)? != w
            || super::scaled_dimension(bh, scale)? != h
        {
            return Err("Video snapshot dimensions and render scale are inconsistent".into());
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    version: u32,
    kind: String,
    reference: Frame,
    png_sha256: String,
    png: String,
}

pub struct VideoFrameSnapshot {
    frame: Frame,
    digest: String,
    png: Vec<u8>,
    pixels: Vec<u8>,
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl VideoFrameSnapshot {
    /// Reads bounded portable snapshot JSON and checks its PNG and image digest.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > VIDEO_SNAPSHOT_MAX_BYTES {
            return Err("Video snapshot exceeds its byte limit".into());
        }
        let packet: Packet = serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid video snapshot: {error}"))?;
        if packet.version != 1 || packet.kind != "liris-video-frame" {
            return Err("Unsupported Video frame snapshot kind or version".into());
        }
        packet.reference.validate()?;
        if packet.png.len() > MAX_PNG.div_ceil(3) * 4 {
            return Err("Video snapshot PNG exceeds its byte limit".into());
        }
        let png = STANDARD
            .decode(packet.png)
            .map_err(|_| "Invalid Video snapshot PNG encoding")?;
        if png.len() > MAX_PNG || sha256(&png) != packet.png_sha256 {
            return Err("Video snapshot PNG digest or size does not match".into());
        }
        let [width, height] = packet.reference.view_size;
        // Match the bounded dimensions before allocating for the RGBA payload.
        if png.get(12..16) != Some(b"IHDR".as_slice())
            || png.get(16..20) != Some(width.to_be_bytes().as_slice())
            || png.get(20..24) != Some(height.to_be_bytes().as_slice())
        {
            return Err("Video snapshot PNG dimensions do not match its metadata".into());
        }
        let (_, _, pixels) = crate::raster::decode_rgba(&png, true)?;
        Ok(Self {
            frame: packet.reference,
            digest: packet.png_sha256,
            png,
            pixels,
        })
    }

    /// Returns metadata without copying the portable image payload.
    pub fn inspect(&self) -> Value {
        json!({"version":1,"kind":"liris-video-frame","reference":self.frame,
               "png_sha256":self.digest,"png_bytes":self.png.len()})
    }

    /// Serializes the validated snapshot without paths or project content beyond the sampled frame.
    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&Packet {
            version: 1,
            kind: "liris-video-frame".into(),
            reference: self.frame.clone(),
            png_sha256: self.digest.clone(),
            png: STANDARD.encode(&self.png),
        })
        .map_err(|error| error.to_string())
    }

    /// Saves one portable reference as a new file.
    pub fn write_new(&self, path: &Path) -> Result<(), String> {
        crate::project::store(path, &self.to_json()?, false).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum VideoSnapshotView {
    Wipe { percent: u8 },
    Difference,
}

fn premultiply(value: u8, alpha: u8) -> u8 {
    ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8
}

fn delta(current: &[u8], reference: &[u8]) -> [u8; 4] {
    let [r, g, b] = [0, 1, 2].map(|channel| {
        premultiply(current[channel], current[3])
            .abs_diff(premultiply(reference[channel], reference[3]))
    });
    [r, g, b, current[3].abs_diff(reference[3])]
}

impl Document {
    /// Captures the same sampled pixels used for native Video diagnostics.
    pub fn take_video_snapshot(
        &self,
        revision: u64,
        frame: u32,
        board: Option<&str>,
    ) -> Result<VideoFrameSnapshot, String> {
        let sample = self.diagnostic_video_sample(frame, board)?;
        let metadata = Frame::describe(&sample, revision, frame);
        metadata.validate()?;
        let [width, height] = sample.size;
        let png = encode_png(width, height, sample.pixels.clone())?;
        if png.len() > MAX_PNG {
            return Err("Video snapshot PNG exceeds its byte limit".into());
        }
        Ok(VideoFrameSnapshot {
            frame: metadata,
            digest: sha256(&png),
            png,
            pixels: sample.pixels,
        })
    }

    /// Produces a proof at the current guarded revision without editing the project.
    pub fn compare_video_snapshot(
        &self,
        snapshot: &VideoFrameSnapshot,
        revision: u64,
        frame: u32,
        board: Option<&str>,
        view: VideoSnapshotView,
    ) -> Result<(Value, Vec<u8>), String> {
        if matches!(view,VideoSnapshotView::Wipe {percent} if percent>100) {
            return Err("Snapshot wipe percentage must be 0 through 100".into());
        }
        let mut sample = self.diagnostic_video_sample(frame, board)?;
        let current = Frame::describe(&sample, revision, frame);
        if current.view_size != snapshot.frame.view_size
            || current.board_size != snapshot.frame.board_size
            || current.scale != snapshot.frame.scale
        {
            return Err(
                "Snapshot and current artboard must have matching dimensions and sampling scale"
                    .into(),
            );
        }
        let [width, height] = current.view_size;
        let split = match view {
            VideoSnapshotView::Wipe { percent } => Some((width * u32::from(percent) + 50) / 100),
            VideoSnapshotView::Difference => None,
        };
        let (mut changed, mut alpha_changed, mut max_delta, mut total) =
            (0u32, 0u32, [0u8; 4], 0u64);
        for (i, (pixel, reference)) in sample
            .pixels
            .chunks_exact_mut(4)
            .zip(snapshot.pixels.chunks_exact(4))
            .enumerate()
        {
            let differences = delta(pixel, reference);
            for (max, n) in max_delta.iter_mut().zip(differences) {
                *max = (*max).max(n);
                total += u64::from(n);
            }
            changed += u32::from(differences != [0; 4]);
            alpha_changed += u32::from(differences[3] != 0);
            match split {
                Some(x) if i % (width as usize) < x as usize => pixel.copy_from_slice(reference),
                Some(_) => {}
                None => {
                    let [r, g, b, a] = differences;
                    pixel.copy_from_slice(&[r.max(a), g.max(a), b.max(a), 255]);
                }
            }
        }
        let png = encode_png(width, height, sample.pixels)?;
        Ok((
            json!({
                "reference":snapshot.inspect(),"current":current,"view":view,"wipe_x":split,
                "changed_pixels":changed,"alpha_changed_pixels":alpha_changed,"max_delta_rgba":max_delta,
                "mean_absolute_channel_delta":total as f64/(f64::from(width)*f64::from(height)*4.0),
                "difference_policy":"Absolute byte differences for premultiplied sRGB R,G,B plus alpha. Display is opaque with the alpha difference as a grayscale floor.",
                "alignment":"Pixel alignment uses viewport-local coordinates. Reference metadata is descriptive and does not authenticate a project.",
            }),
            png,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted(width: u32, fill: &str) -> Document {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"4\"><rect id=\"wash\" width=\"{width}\" height=\"4\" fill=\"{fill}\" opacity=\".5\"/></svg>"
        );
        let mut doc = Document::from_svg(&svg).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":4})])
            .unwrap();
        doc
    }

    #[test]
    fn portable_frame_roundtrip_and_wipe_use_exact_native_pixels() {
        let original = painted(8, "#e01020");
        let current = painted(8, "#1020e0");
        let created = original.take_video_snapshot(3, 0, None).unwrap();
        let reference = VideoFrameSnapshot::read(&created.to_json().unwrap()).unwrap();
        assert_eq!(reference.inspect(), created.inspect());
        let current_sample = current.diagnostic_video_sample(2, None).unwrap();
        let (report, proof) = current
            .compare_video_snapshot(
                &reference,
                5,
                2,
                None,
                VideoSnapshotView::Wipe { percent: 50 },
            )
            .unwrap();
        let (_, _, pixels) = crate::raster::decode_rgba(&proof, true).unwrap();
        for ((result, source), target) in pixels
            .chunks_exact(32)
            .zip(reference.pixels.chunks_exact(32))
            .zip(current_sample.pixels.chunks_exact(32))
        {
            assert_eq!(&result[..16], &source[..16]);
            assert_eq!(&result[16..], &target[16..]);
        }
        assert_eq!(report["reference"]["reference"]["revision"], 3);
        assert_eq!(report["current"]["revision"], 5);
        assert_eq!(report["alpha_changed_pixels"], 0);
        assert_eq!(report["changed_pixels"], 32);
    }

    #[test]
    fn rejects_invalid_portable_content_and_incompatible_boards() {
        let source = painted(8, "#1020e0");
        let reference = source.take_video_snapshot(3, 0, None).unwrap();
        let bytes = reference.to_json().unwrap();
        let packet: Value = serde_json::from_slice(&bytes).unwrap();
        for (key, value) in [
            ("version", json!(2)),
            ("png", json!("aA==")),
            ("png_sha256", json!("old")),
        ] {
            let mut invalid = packet.clone();
            invalid[key] = value;
            assert!(VideoFrameSnapshot::read(&serde_json::to_vec(&invalid).unwrap()).is_err());
        }
        let different = painted(9, "#1020e0");
        assert!(
            different
                .compare_video_snapshot(&reference, 3, 0, None, VideoSnapshotView::Difference)
                .is_err()
        );
        assert!(
            source
                .compare_video_snapshot(
                    &reference,
                    3,
                    0,
                    None,
                    VideoSnapshotView::Wipe { percent: 101 }
                )
                .is_err()
        );
        assert_eq!(delta(&[255, 200, 20, 0], &[0, 0, 0, 0]), [0; 4]);
        assert_eq!(
            delta(&[255, 127, 0, 128], &[255, 255, 255, 0]),
            [128, 64, 0, 128]
        );
        let (report, png) = source
            .compare_video_snapshot(&reference, 4, 0, None, VideoSnapshotView::Difference)
            .unwrap();
        assert_eq!(report["changed_pixels"], 0);
        let (_, _, pixels) = crate::raster::decode_rgba(&png, true).unwrap();
        assert!(pixels.chunks_exact(4).all(|pixel| pixel == [0, 0, 0, 255]));
    }
}
