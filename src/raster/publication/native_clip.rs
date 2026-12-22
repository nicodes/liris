use resvg::tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use serde::{Deserialize, Serialize};

use super::NativeImageViewport;

/// Closed contours measured as fractions of the original image bounds.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeImageClip {
    pub(crate) contours: Vec<Vec<NativeImagePathPoint>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeImagePathPoint {
    pub(crate) anchor: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) handles: Option<[[f64; 2]; 2]>,
}

impl NativeImageClip {
    pub(crate) const MAX_CONTOURS: usize = 32;
    pub(crate) const MAX_POINTS: usize = 1024;

    pub(crate) fn valid(&self) -> bool {
        (1..=Self::MAX_CONTOURS).contains(&self.contours.len())
            && self.contours.iter().map(Vec::len).sum::<usize>() <= Self::MAX_POINTS
            && self.contours.iter().all(|contour| {
                contour.len() >= 3
                    && contour.iter().all(|point| {
                        std::iter::once(point.anchor)
                            .chain(point.handles.into_iter().flatten())
                            .flatten()
                            .all(|coord| (-1.0..=2.0).contains(&coord))
                    })
            })
    }

    pub(super) fn coverage(
        &self,
        viewport: NativeImageViewport,
        width: u32,
        height: u32,
    ) -> Result<Mask, String> {
        if !self.valid() {
            return Err("Invalid verified native image clipping path".into());
        }
        let [left, top, right, bottom] = viewport.rect;
        let map = |[x, y]: [f64; 2]| {
            [
                ((x - left) * f64::from(width) / (right - left)) as f32,
                ((y - top) * f64::from(height) / (bottom - top)) as f32,
            ]
        };
        let mut builder = PathBuilder::new();
        for contour in &self.contours {
            let [x, y] = map(contour[0].anchor);
            builder.move_to(x, y);
            for (previous, next) in contour.iter().zip(contour.iter().cycle().skip(1)) {
                let [x, y] = map(next.anchor);
                if previous.handles.is_some() || next.handles.is_some() {
                    let [x1, y1] = map(previous.handles.map_or(previous.anchor, |p| p[1]));
                    let [x2, y2] = map(next.handles.map_or(next.anchor, |p| p[0]));
                    builder.cubic_to(x1, y1, x2, y2, x, y);
                } else {
                    builder.line_to(x, y);
                }
            }
            builder.close();
        }
        let path = builder
            .finish()
            .ok_or("Invalid native image clipping path")?;
        let mut mask =
            Mask::new(width, height).ok_or("Cannot allocate native image clipping mask")?;
        mask.fill_path(&path, FillRule::EvenOdd, true, Transform::identity());
        if !mask.data().iter().any(|&coverage| coverage != 0) {
            return Err(
                "Native image clipping path leaves no visible coverage in the frame".into(),
            );
        }
        Ok(mask)
    }
}
