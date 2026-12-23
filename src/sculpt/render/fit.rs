use serde::Serialize;

use super::{Config, Document, Pose, Projection, RasterCamera, SculptRenderOptions, View, raster};
use crate::sculpt::{Point, camera};

/// Read-only suggestion for the native Sculpt mesh PNG camera.
#[derive(Debug, Serialize)]
pub struct SculptCameraFit {
    pub pose: Pose,
    pub width: u32,
    pub height: u32,
    pub margin: u32,
    /// Continuous pixel coordinates in left, top, right, bottom order.
    pub bounds: [f64; 4],
    pub frame: Option<u32>,
    pub object: Option<String>,
}

impl Document {
    /// Fits a view to the whole visible mesh scene or one evaluated object.
    pub fn fit_sculpt_camera(
        &self,
        options: &SculptRenderOptions,
        margin: u32,
        object: Option<&str>,
    ) -> Result<SculptCameraFit, String> {
        options.validate()?;
        let inset = f64::from(margin) + 1.0;
        if inset * 2.0 >= f64::from(options.width.min(options.height)) {
            return Err("Sculpt camera fit margin must leave more than two pixels of image area on both axes".into());
        }
        if let Some(frame) = options.frame {
            self.require_sculpt_physics_frame(frame)?;
            let sampled = self.at_frame(frame)?;
            let mut report = sampled.fit_sculpt_camera(
                &SculptRenderOptions {
                    frame: None,
                    ..options.clone()
                },
                margin,
                object,
            )?;
            report.frame = Some(frame);
            return Ok(report);
        }
        let saved = options
            .camera
            .as_deref()
            .map(|name| self.camera_pose(name))
            .transpose()?;
        let config = options.config(saved)?;
        if config.eye.is_some() {
            return Err("fit-camera moves a camera in radii of the mesh. A camera with from and look_at stays where it is.".into());
        }
        if config.view == View::Uv || options.lighting.is_some() {
            return Err("Sculpt camera fit requires the native 3D mesh view".into());
        }
        self.with_sculpt_evaluation(|document| {
            document.fit_evaluated_camera(options, config, saved, inset, margin, object)
        })
    }

    fn fit_evaluated_camera(
        &self,
        options: &SculptRenderOptions,
        config: Config,
        saved: Option<Pose>,
        inset: f64,
        margin: u32,
        object: Option<&str>,
    ) -> Result<SculptCameraFit, String> {
        let objects = self.evaluated_sculpt_scene()?;
        let bounds = self.sculpt_raster_bounds(&objects)?;
        let selected = object.map(|id| self.sculpt_object_state(id)).transpose()?;
        let mut camera = RasterCamera::new(bounds, &config);
        let mut points = Vec::new();
        let in_scope = || {
            objects.iter().filter(|(sculpt, _)| {
                selected.is_none_or(|selected| std::ptr::eq(selected, *sculpt))
            })
        };
        for (_, mesh) in in_scope() {
            let mut used = vec![false; mesh.positions.len()];
            for index in mesh.triangles.iter().flatten() {
                used[*index as usize] = true;
            }
            points.extend(
                mesh.positions
                    .iter()
                    .zip(used)
                    .filter(|&(_, used)| used)
                    .map(|(&point, _)| camera.view(point)),
            );
        }
        if points.is_empty() {
            return Err(
                "Sculpt camera fit requires visible surface geometry for the requested scope"
                    .into(),
            );
        }
        let aperture = camera.image_center.map(|half| half - inset);
        let original_depth = camera.view_target(config.target)[2];
        let mut depth = original_depth;
        let mut solution = solve(&camera, &points, aperture, depth);
        if solution.is_none() && depth != 0.0 {
            depth = 0.0;
            solution = solve(&camera, &points, aperture, depth);
        }
        if solution.is_none() && config.projection == Projection::Perspective {
            depth = 0.0;
            camera.distance = camera::MAX_DISTANCE;
            solution = solve(&camera, &points, aperture, depth);
        }
        let (zoom, center) = solution.ok_or(
            "Sculpt camera cannot fit this geometry at the requested aspect ratio and margin within the camera limits",
        )?;
        let pose = Pose {
            projection: config.projection,
            yaw: saved.map_or(options.yaw, |pose| pose.yaw),
            pitch: saved.map_or(options.pitch, |pose| pose.pitch),
            zoom,
            target: camera.world_target([center[0], center[1], depth]),
            distance: camera.distance,
            eye: None,
        };
        pose.validate()?;
        drop(points);
        let mut bounds = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for (_, mesh) in in_scope() {
            let projected: Vec<_> = mesh
                .positions
                .iter()
                .map(|&position| {
                    camera
                        .project(camera.relative_view(position, pose.target), pose.zoom)
                        .0
                })
                .collect();
            for indices in mesh.triangles {
                let triangle = indices.map(|index| projected[index as usize]);
                if raster::has_triangle_area(triangle) {
                    for [x, y] in triangle {
                        bounds = [
                            bounds[0].min(x),
                            bounds[1].min(y),
                            bounds[2].max(x),
                            bounds[3].max(y),
                        ];
                    }
                }
            }
        }
        let margin_px = f64::from(margin);
        if !bounds.iter().all(|coordinate| coordinate.is_finite())
            || bounds[0] < margin_px
            || bounds[1] < margin_px
            || bounds[2] > f64::from(config.width) - margin_px
            || bounds[3] > f64::from(config.height) - margin_px
            || bounds[0] >= bounds[2]
            || bounds[1] >= bounds[3]
        {
            return Err(
                "Sculpt camera cannot verify a nonempty projection with the requested margin"
                    .into(),
            );
        }
        Ok(SculptCameraFit {
            pose,
            width: config.width,
            height: config.height,
            margin,
            bounds,
            frame: None,
            object: object.map(str::to_owned),
        })
    }
}

/// At fixed depth and zoom, each vertex bounds the allowable horizontal and
/// vertical target coordinates. Their rectangle must intersect the target disk.
fn solve(
    camera: &RasterCamera,
    points: &[Point],
    aperture: [f64; 2],
    depth: f64,
) -> Option<(f64, [f64; 2])> {
    // Keep the reconstructed target strictly within the pose's unit sphere.
    let radius = ((1.0_f64 - 1e-12).powi(2) - depth * depth).sqrt();
    if !radius.is_finite() {
        return None;
    }
    let viable = |zoom: f64| {
        let extent = aperture.map(|axis| axis / (camera.scale * zoom));
        let mut low = [f64::NEG_INFINITY; 2];
        let mut high = [f64::INFINITY; 2];
        for &[x, y, z] in points {
            let distance = camera.denominator(z - depth);
            if !distance.is_finite() || distance <= 0.0 {
                return None;
            }
            for (axis, coord) in [x, y].into_iter().enumerate() {
                low[axis] = low[axis].max(coord - extent[axis] * distance);
                high[axis] = high[axis].min(coord + extent[axis] * distance);
            }
        }
        if low[0] > high[0] || low[1] > high[1] {
            return None;
        }
        let near = [
            0.0_f64.clamp(low[0], high[0]),
            0.0_f64.clamp(low[1], high[1]),
        ];
        if near[0].hypot(near[1]) > radius {
            return None;
        }
        Some((low, high, near))
    };

    let mut zoom = camera::MIN_ZOOM;
    let mut upper = camera::MAX_ZOOM;
    let mut rect = viable(zoom)?;
    if let Some(maximum) = viable(upper) {
        zoom = upper;
        rect = maximum;
    } else {
        for _ in 0..24 {
            let candidate = zoom.midpoint(upper);
            if let Some(next) = viable(candidate) {
                zoom = candidate;
                rect = next;
            } else {
                upper = candidate;
            }
        }
    }

    let (low, high, near) = rect;
    let middle = std::array::from_fn(|axis| low[axis].midpoint(high[axis]));
    if middle[0].hypot(middle[1]) <= radius {
        return Some((zoom, middle));
    }
    // Move towards the center only as far as the legal target disk allows.
    let mut first = 0.0_f64;
    let mut last = 1.0_f64;
    let along = |fraction: f64| {
        std::array::from_fn::<_, 2, _>(|axis| near[axis] + fraction * (middle[axis] - near[axis]))
    };
    for _ in 0..24 {
        let fraction = first.midpoint(last);
        let [x, y] = along(fraction);
        if x.hypot(y) <= radius {
            first = fraction;
        } else {
            last = fraction;
        }
    }
    Some((zoom, along(first)))
}
