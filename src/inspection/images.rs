use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{Evidence, MAX_SCREENSHOT_PIXELS, Tolerance, dimensions, identifier, premultiply};
use crate::raster;

#[derive(Debug, Serialize)]
struct ImageInfo<'a> {
    observation: &'a str,
    width: u32,
    height: u32,
    sha256: String,
}

impl<'a> ImageInfo<'a> {
    fn new(observation: &'a str, bytes: &[u8]) -> Result<Self, String> {
        let [width, height] = dimensions(bytes)?;
        Ok(Self {
            observation,
            width,
            height,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct Report<'a> {
    baseline: ImageInfo<'a>,
    comparison: ImageInfo<'a>,
    tolerance: Tolerance,
    comparable: bool,
    passed: bool,
    status: &'static str,
    byte_identical: bool,
    counts: Option<Statistics>,
}

#[derive(Debug, Serialize)]
pub(super) struct Statistics {
    total_pixels: u32,
    strict_differing_pixels: u32,
    pub(super) differing_pixels: u32,
    differing_fraction: f64,
    pub(super) peak_channel_difference: u8,
    /// [left, top, right, bottom], with exclusive right and bottom.
    bounds: Option<[u32; 4]>,
}

impl Statistics {
    fn identical(total_pixels: u32) -> Self {
        Self {
            total_pixels,
            strict_differing_pixels: 0,
            differing_pixels: 0,
            differing_fraction: 0.0,
            peak_channel_difference: 0,
            bounds: None,
        }
    }
}

pub struct Comparison<'a> {
    pub report: Report<'a>,
    pub png: Option<Vec<u8>>,
}

impl Evidence {
    /// Compares only PNGs already saved in the explicitly approved capture.
    pub fn compare_saved_images<'a>(
        &self,
        baseline: &'a str,
        comparison: &'a str,
        tolerance: Tolerance,
        image: bool,
    ) -> Result<Comparison<'a>, String> {
        if u64::from(tolerance.pixels) > MAX_SCREENSHOT_PIXELS {
            return Err("pixel tolerance exceeds the screenshot area limit".into());
        }
        let bytes = |id| {
            identifier(id)?;
            self.screenshot(id)?
                .ok_or_else(|| format!("No saved screenshot for observation {id:?}"))
        };
        let a = bytes(baseline)?;
        let b = bytes(comparison)?;
        let baseline = ImageInfo::new(baseline, &a)?;
        let comparison = ImageInfo::new(comparison, &b)?;
        let mut report = Report {
            comparable: (baseline.width, baseline.height) == (comparison.width, comparison.height),
            baseline,
            comparison,
            tolerance,
            byte_identical: a == b,
            status: "different_dimensions",
            passed: false,
            counts: None,
        };
        if !report.comparable {
            return Ok(Comparison { report, png: None });
        }

        // Validate the stored PNG once even when bytes match exactly.
        let (width, height, rgba) = raster::decode_rgba(&a, true)?;
        let mut mask = image.then(|| vec![0; rgba.len()]);
        let counts = if report.byte_identical {
            Statistics::identical(width * height)
        } else {
            let (_, _, other) = raster::decode_rgba(&b, true)?;
            statistics(width, &rgba, &other, tolerance.channel, mask.as_deref_mut())
        };
        let png = mask
            .map(|rgba| {
                raster::encode_image(width, height, rgba).map(|encoded| (*encoded.png).clone())
            })
            .transpose()?;
        report.passed = counts.differing_pixels <= tolerance.pixels;
        report.status = if report.passed {
            "matched"
        } else {
            "pixel_difference"
        };
        report.counts = Some(counts);
        Ok(Comparison { report, png })
    }
}

pub(super) fn statistics(
    width: u32,
    a: &[u8],
    b: &[u8],
    channel: u8,
    mut mask: Option<&mut [u8]>,
) -> Statistics {
    let mut stats = Statistics::identical((a.len() / 4) as u32);
    for (index, (a, b)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        let mut delta = a[3].abs_diff(b[3]);
        for i in 0..3 {
            delta = delta.max(premultiply(a[i], a[3]).abs_diff(premultiply(b[i], b[3])));
        }
        stats.peak_channel_difference = stats.peak_channel_difference.max(delta);
        stats.strict_differing_pixels += u32::from(delta > 0);
        if delta <= channel {
            continue;
        }
        stats.differing_pixels += 1;
        let index = index as u32;
        let x = index % width;
        let y = index / width;
        let bounds = stats.bounds.get_or_insert([x, y, x + 1, y + 1]);
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x + 1);
        bounds[3] = bounds[3].max(y + 1);
        if let Some(mask) = mask.as_deref_mut() {
            let offset = index as usize * 4;
            mask[offset..offset + 4].copy_from_slice(&[255, 48, 92, 255]);
        }
    }
    stats.differing_fraction = f64::from(stats.differing_pixels) / f64::from(stats.total_pixels);
    stats
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;

    use super::*;

    fn encoded(width: u32, height: u32, pixels: &[[u8; 4]]) -> String {
        let png = raster::encode_image(width, height, pixels.iter().flatten().copied().collect())
            .unwrap();
        STANDARD.encode(png.png.as_slice())
    }

    fn fixture() -> Evidence {
        let first = [
            [200, 2, 5, 0],
            [100, 40, 40, 255],
            [50, 40, 50, 100],
            [120, 20, 12, 255],
            [27, 60, 40, 30],
            [100, 60, 40, 255],
        ];
        let mut second = first;
        second[0] = [3, 250, 100, 0]; // Invisible RGB.
        second[1] = [110, 40, 40, 255]; // Exactly ten byte levels.
        second[4] = [27, 60, 40, 44]; // Alpha is the largest difference, fourteen levels.
        second[5] = [100, 60, 80, 255];
        let base = encoded(3, 2, &first);
        let step = |id: &str, screenshot| {
            json!({
                "id":id,"action":"Observe local card","facts":[{"id":"recorded","value":true}],
                "screenshot_png":screenshot
            })
        };
        let value = json!({
            "version":1,"project_label":"Local cards",
            "scope":{"sample":"cards","implementation":"test","local_boundary":"Original local artwork"},
            "steps":[step("before",base.clone()),step("after",encoded(3,2,&second)),
                     step("identical",base),step("small",encoded(1,1,&[[0;4]]))]
        });
        Evidence::read(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    #[test]
    fn image_comparison_counts_premultiplied_alpha_and_exact_threshold_bounds() {
        let evidence = fixture();
        let tolerance = Tolerance {
            channel: 10,
            pixels: 2,
        };
        let result = evidence
            .compare_saved_images("before", "after", tolerance, true)
            .unwrap();
        let stats = result.report.counts.unwrap();
        assert!(result.report.passed);
        assert_eq!(stats.total_pixels, 6);
        assert_eq!(stats.strict_differing_pixels, 3);
        assert_eq!(stats.differing_pixels, 2);
        assert_eq!(stats.differing_fraction, 2.0 / 6.0);
        assert_eq!(stats.peak_channel_difference, 40);
        assert_eq!(stats.bounds, Some([1, 1, 3, 2]));
        let (width, height, pixels) = raster::decode_rgba(&result.png.unwrap(), true).unwrap();
        assert_eq!((width, height), (3, 2));
        assert_eq!(pixels[..16], [0; 16]);
        assert_eq!(pixels[16..], [255, 48, 92, 255, 255, 48, 92, 255]);
        let result = evidence
            .compare_saved_images(
                "before",
                "after",
                Tolerance {
                    channel: 9,
                    pixels: 2,
                },
                false,
            )
            .unwrap();
        assert!(!result.report.passed);
        assert_eq!(result.report.counts.unwrap().bounds, Some([1, 0, 3, 2]));
        assert!(result.png.is_none());
    }

    #[test]
    fn image_comparison_returns_blank_exact_masks_and_no_unequal_size_artifact() {
        let evidence = fixture();
        let result = evidence
            .compare_saved_images("before", "identical", Tolerance::default(), true)
            .unwrap();
        assert!(result.report.byte_identical && result.report.passed);
        assert_eq!(result.report.counts.unwrap().bounds, None);
        let (_, _, pixels) = raster::decode_rgba(&result.png.unwrap(), true).unwrap();
        assert_eq!(pixels, [0; 24]);

        let mismatch = evidence
            .compare_saved_images("before", "small", Tolerance::default(), true)
            .unwrap();
        assert!(!mismatch.report.comparable && !mismatch.report.passed);
        assert_eq!(mismatch.report.status, "different_dimensions");
        assert!(mismatch.report.counts.is_none() && mismatch.png.is_none());
        assert!(
            evidence
                .compare_saved_images("before", "unknown", Tolerance::default(), false)
                .is_err()
        );
        assert!(
            evidence
                .compare_saved_images(
                    "before",
                    "after",
                    Tolerance {
                        channel: 0,
                        pixels: 2_073_601
                    },
                    false
                )
                .is_err()
        );
    }
}
