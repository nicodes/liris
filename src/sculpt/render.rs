use serde::{Deserialize, Serialize};

use crate::png_render::encode_png;

use super::camera::{self, Eye, Pose, Projection};
use super::{Bounds, Document, EvaluatedMesh, Point, dot};

mod fit;
mod ink;
pub use fit::SculptCameraFit;
pub use ink::SculptInk;
mod material;
mod path;
pub use path::{SculptOfflineWork, SculptPathOptions, SculptPathReport, ToneMapping};
mod raster;
pub(super) mod texture;
mod texture_ray;
pub use texture_ray::SculptTextureRay;

use texture::Sampler;

use raster::{ScreenPoint, ScreenVertex, Segment, Triangle, rasterize};

/// Maximum width or height for a Sculpt PNG render.
pub const SCULPT_PNG_MAX_DIMENSION: u32 = 4096;
/// Maximum total pixels for a Sculpt PNG render.
pub const SCULPT_PNG_MAX_PIXELS: u64 = 4_194_304;

/// Camera and output settings for a Sculpt PNG render.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SculptRenderOptions {
    pub width: u32,
    pub height: u32,
    pub view: String,
    pub projection: String,
    /// Azimuth in degrees.
    pub yaw: f64,
    /// Elevation in degrees.
    pub pitch: f64,
    pub zoom: f64,
    /// Mesh-relative target offset in bounding radii.
    pub target: [f64; 3],
    /// Eye distance in bounding radii for perspective projection.
    pub distance: f64,
    /// A camera in the units of the scene, instead of the fields in radii.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eye: Option<Eye>,
    pub camera: Option<String>,
    pub background: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lighting: Option<String>,
    /// The look of the ink view. Without it, the view has its default look.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<SculptInk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
}

impl Default for SculptRenderOptions {
    fn default() -> Self {
        let pose = Pose::default();
        Self {
            width: 960,
            height: 720,
            view: "shaded".into(),
            projection: pose.projection.as_str().into(),
            yaw: pose.yaw,
            pitch: pose.pitch,
            zoom: pose.zoom,
            target: pose.target,
            distance: pose.distance,
            eye: None,
            camera: None,
            background: "transparent".into(),
            lighting: None,
            ink: None,
            frame: None,
        }
    }
}

impl SculptRenderOptions {
    /// Checks render settings without allocating a screen buffer or reading a mesh.
    pub fn validate(&self) -> Result<(), String> {
        self.config(None).map(|_| ())
    }

    fn config(&self, saved: Option<Pose>) -> Result<Config, String> {
        if !(1..=SCULPT_PNG_MAX_DIMENSION).contains(&self.width)
            || !(1..=SCULPT_PNG_MAX_DIMENSION).contains(&self.height)
        {
            return Err(format!(
                "Sculpt PNG dimensions must be between 1 and {SCULPT_PNG_MAX_DIMENSION}"
            ));
        }
        if u64::from(self.width) * u64::from(self.height) > SCULPT_PNG_MAX_PIXELS {
            return Err(format!(
                "Sculpt PNG exceeds the {SCULPT_PNG_MAX_PIXELS} pixel limit"
            ));
        }
        let view = match self.view.as_str() {
            "shaded" => View::Shaded,
            "color" => View::Color,
            "material" => View::Material,
            "roughness" => View::Roughness,
            "metallic" => View::Metallic,
            "wire" => View::Wire,
            "uv" => View::Uv,
            "ink" => View::Ink,
            _ => return Err(
                "Sculpt PNG view must be shaded, color, material, ink, roughness, metallic, wire or uv"
                    .into(),
            ),
        };
        if self.lighting.is_some() && view != View::Material {
            return Err("Sculpt named lighting requires the material view".into());
        }
        if self.ink.is_some() && view != View::Ink {
            return Err("The settings of lines and bands require the ink view".into());
        }
        let ink = (view == View::Ink)
            .then(|| {
                let ink = self.ink.clone().unwrap_or_default();
                ink.checked(self.width, self.height)
            })
            .transpose()?;
        let pose = Pose {
            projection: Projection::from_str(&self.projection)?,
            yaw: self.yaw,
            pitch: self.pitch,
            zoom: self.zoom,
            target: self.target,
            distance: self.distance,
            eye: self.eye,
        };
        pose.validate()?;
        if pose.eye.is_some() && view == View::Uv {
            return Err("The uv view has no camera in the scene".into());
        }
        if let Some(name) = &self.camera {
            camera::validate_name(name)?;
            if view == View::Uv || pose != Pose::default() {
                return Err(
                    "A saved Sculpt camera requires a 3D view and exclusive camera settings".into(),
                );
            }
        }
        let background = parse_background(&self.background)?;
        let pose = saved.unwrap_or(pose);
        Ok(Config {
            width: self.width,
            height: self.height,
            view,
            projection: pose.projection,
            yaw: pose.yaw.rem_euclid(360.0).to_radians(),
            pitch: pose.pitch.to_radians(),
            zoom: pose.zoom,
            target: pose.target,
            distance: pose.distance,
            eye: pose.eye,
            background,
            textures: Sampler::new(ink),
        })
    }
}

fn parse_background(value: &str) -> Result<[u8; 4], String> {
    if value == "transparent" {
        return Ok([0; 4]);
    }
    let Some(hex) = value
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    else {
        return Err("Sculpt PNG background must be transparent or #RRGGBB".into());
    };
    let rgb = u32::from_str_radix(hex, 16).expect("validated hex background");
    Ok([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Shaded,
    Color,
    Material,
    Ink,
    Roughness,
    Metallic,
    Wire,
    Uv,
}

struct Config {
    width: u32,
    height: u32,
    view: View,
    projection: Projection,
    yaw: f64,
    pitch: f64,
    zoom: f64,
    target: Point,
    distance: f64,
    /// Overrides the fields in radii, as soon as `aim` knows the bounds.
    eye: Option<Eye>,
    background: [u8; 4],
    textures: Sampler,
}

impl Config {
    fn aim(&mut self, center: Point, radius: f64) -> Result<(), String> {
        if let Some(eye) = self.eye {
            let pose = eye.pose(center, radius)?;
            self.yaw = pose.yaw.to_radians();
            self.pitch = pose.pitch.to_radians();
            self.zoom = pose.zoom;
            self.target = pose.target;
            self.distance = pose.distance;
        }
        Ok(())
    }
}

pub(super) const COLORS: [Point; 5] = [
    [0.58, 0.77, 0.86],
    [0.85, 0.64, 0.44],
    [0.66, 0.67, 0.86],
    [0.44, 0.78, 0.71],
    [0.85, 0.55, 0.62],
];

impl Document {
    /// Renders the evaluated Sculpt mesh as a PNG without browser or GPU dependencies.
    pub fn render_mesh_png(&self, options: &SculptRenderOptions) -> Result<Vec<u8>, String> {
        self.render_mesh_png_with_projection(options)
            .map(|(png, _)| png)
    }

    pub(crate) fn render_mesh_png_with_projection(
        &self,
        options: &SculptRenderOptions,
    ) -> Result<(Vec<u8>, &'static str), String> {
        if options.lighting.is_some() {
            if let Some(frame) = options.frame {
                self.require_sculpt_physics_frame(frame)?;
                let sampled = self.at_frame(frame)?;
                let settings = SculptRenderOptions {
                    frame: None,
                    ..options.clone()
                };
                return sampled.render_mesh_png_with_projection(&settings);
            }
            let settings = SculptPathOptions {
                camera: options.clone(),
                samples: 1,
                bounces: 1,
                ..SculptPathOptions::default()
            };
            let (png, report) = self.render_sculpt_path(&settings, |_, _| {}, || false)?;
            return Ok((png, report.projection));
        }
        let (pixels, projection) = self.render_sculpt_rgba(options)?;
        Ok((
            encode_png(options.width, options.height, pixels)?,
            projection,
        ))
    }

    /// The straight RGBA pixels of a picture.
    pub(crate) fn render_sculpt_rgba(
        &self,
        options: &SculptRenderOptions,
    ) -> Result<(Vec<u8>, &'static str), String> {
        if let Some(frame) = options.frame {
            self.require_sculpt_physics_frame(frame)?;
            let sampled = self.at_frame(frame)?;
            let settings = SculptRenderOptions {
                frame: None,
                ..options.clone()
            };
            return sampled.render_sculpt_rgba(&settings);
        }
        self.with_sculpt_evaluation(|document| document.render_evaluated_mesh_rgba(options))
    }

    /// The middle and the radius that the cameras of this document count in.
    pub(super) fn sculpt_view_frame(&self) -> Result<(Point, f64), String> {
        self.with_sculpt_evaluation(|document| {
            let objects = document.evaluated_sculpt_scene()?;
            Ok(sculpt_fitted_bounds(
                document.sculpt_raster_bounds(&objects)?,
            ))
        })
    }

    fn sculpt_raster_bounds(
        &self,
        objects: &[(&super::Sculpt, EvaluatedMesh<'_>)],
    ) -> Result<Bounds, String> {
        match self.sculpt_frame_bounds {
            Some(bounds) => Ok(bounds),
            None => Bounds::of(
                objects
                    .iter()
                    .flat_map(|(_, mesh)| [mesh.bounds.min, mesh.bounds.max]),
            ),
        }
    }

    fn render_evaluated_mesh_rgba(
        &self,
        options: &SculptRenderOptions,
    ) -> Result<(Vec<u8>, &'static str), String> {
        let saved = options
            .camera
            .as_deref()
            .map(|name| self.camera_pose(name))
            .transpose()?;
        let mut config = options.config(saved)?;
        let pixels = if config.view == View::Uv {
            rasterize(&uv_segments(&self.evaluated_mesh()?, &config), &config)?
        } else {
            let objects = self.evaluated_sculpt_scene()?;
            let bounds = self.sculpt_raster_bounds(&objects)?;
            let (center, radius) = sculpt_fitted_bounds(bounds);
            config.aim(center, radius)?;
            if config.view == View::Material {
                config.textures.lighting = Some(Box::new(material::Lighting::new(&config)));
            }
            let mut offset = 0;
            let mut surfaces = Vec::new();
            for (number, (sculpt, mesh)) in objects.iter().enumerate() {
                if config.view != View::Wire {
                    config
                        .textures
                        .append(Sampler::load(self, sculpt, mesh, config.view)?);
                }
                let first = surfaces.len();
                surfaces.extend(surface_triangles(mesh, bounds, offset, &config));
                for triangle in &mut surfaces[first..] {
                    triangle.object = number as u8 + 1;
                }
                offset += mesh.materials.len();
            }
            match config.textures.ink {
                Some(ink) => ink::draw(&surfaces, &config, ink)?,
                None => rasterize(&surfaces, &config)?,
            }
        };
        Ok((pixels, config.projection.as_str()))
    }
}

pub(super) fn sculpt_fitted_bounds(bounds: Bounds) -> (Point, f64) {
    let center = bounds.center();
    let half: Point = std::array::from_fn(|axis| bounds.max[axis] * 0.5 - bounds.min[axis] * 0.5);
    let radius = half[0].hypot(half[1]).hypot(half[2]);
    let radius = if radius > 0.0 { radius } else { 1.0 };
    (center, radius)
}

pub(super) fn camera_axes(yaw: f64, pitch: f64) -> [Point; 3] {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    [
        [cy, 0.0, -sy],
        [-sy * sp, cp, -cy * sp],
        [sy * cp, sp, cy * cp],
    ]
}

fn camera_scale(projection: Projection, width: f64, height: f64) -> f64 {
    match projection {
        Projection::Ortho => width.min(height) * 0.40,
        Projection::Perspective => height * 0.5 / camera::half_view().tan(),
    }
}

/// The distance from the eye where a perspective picture starts, in radii.
const NEAR: f64 = 0.001;

struct RasterCamera {
    center: Point,
    radius: f64,
    axes: [Point; 3],
    image_center: ScreenPoint,
    scale: f64,
    projection: Projection,
    distance: f64,
}

impl RasterCamera {
    fn new(bounds: Bounds, config: &Config) -> Self {
        let (center, radius) = sculpt_fitted_bounds(bounds);
        let width = f64::from(config.width);
        let height = f64::from(config.height);
        Self {
            center,
            radius,
            axes: camera_axes(config.yaw, config.pitch),
            image_center: [width * 0.5, height * 0.5],
            scale: camera_scale(config.projection, width, height),
            projection: config.projection,
            distance: config.distance,
        }
    }

    fn view(&self, position: Point) -> Point {
        self.relative_view(position, [0.0; 3])
    }

    fn relative_view(&self, position: Point, target: Point) -> Point {
        self.view_target(std::array::from_fn(|axis| {
            (position[axis] - self.center[axis]) / self.radius - target[axis]
        }))
    }

    fn view_target(&self, offset: Point) -> Point {
        self.axes.map(|axis| dot(offset, axis))
    }

    fn world_target(&self, view: Point) -> Point {
        std::array::from_fn(|axis| dot(view, self.axes.map(|basis| basis[axis])))
    }

    fn denominator(&self, toward: f64) -> f64 {
        match self.projection {
            Projection::Ortho => 1.0,
            Projection::Perspective => self.distance - toward,
        }
    }

    /// Whether a point is too near to the eye, or behind it.
    fn hides(&self, view: Point) -> bool {
        self.projection == Projection::Perspective && self.denominator(view[2]) < NEAR
    }

    fn project(&self, [right, up, toward]: Point, zoom: f64) -> (ScreenPoint, f64, f64) {
        let inverse_distance = self.denominator(toward).recip();
        let depth = match self.projection {
            Projection::Ortho => toward,
            Projection::Perspective => inverse_distance,
        };
        let scale = self.scale * zoom * inverse_distance;
        (
            [
                self.image_center[0] + right * scale,
                self.image_center[1] - up * scale,
            ],
            depth,
            inverse_distance,
        )
    }

    fn vertex(&self, view: Point, normal: Point, uv: [f64; 2], zoom: f64) -> ScreenVertex {
        let (point, depth, inverse_distance) = self.project(view, zoom);
        ScreenVertex {
            point,
            depth,
            weighted_normal: normal.map(|component| component * inverse_distance),
            weighted_uv: uv.map(|component| component * inverse_distance),
            inverse_distance,
        }
    }
}

/// The corners of a mesh on the picture. A corner behind the eye has no place there.
fn surface_vertices(
    mesh: &EvaluatedMesh<'_>,
    bounds: Bounds,
    config: &Config,
) -> Vec<Option<ScreenVertex>> {
    let camera = RasterCamera::new(bounds, config);
    mesh.positions
        .iter()
        .zip(&mesh.normals)
        .zip(mesh.uvs)
        .map(|((position, &normal), uv)| {
            let view = camera.relative_view(*position, config.target);
            (!camera.hides(view)).then(|| camera.vertex(view, normal, *uv, config.zoom))
        })
        .collect()
}

/// The part of a triangle in front of the eye, as a fan of triangles.
fn clipped_vertices(
    mesh: &EvaluatedMesh<'_>,
    indices: [u32; 3],
    camera: &RasterCamera,
    config: &Config,
) -> Vec<[ScreenVertex; 3]> {
    let corners = indices.map(|index| {
        let index = index as usize;
        let view = camera.relative_view(mesh.positions[index], config.target);
        (view, mesh.normals[index], mesh.uvs[index])
    });
    let mut outline = Vec::with_capacity(4);
    for (index, &(view, normal, uv)) in corners.iter().enumerate() {
        let (next_view, next_normal, next_uv) = corners[(index + 1) % 3];
        if !camera.hides(view) {
            outline.push(camera.vertex(view, normal, uv, config.zoom));
        }
        if camera.hides(view) != camera.hides(next_view) {
            let start = camera.denominator(view[2]);
            let part = (NEAR - start) / (camera.denominator(next_view[2]) - start);
            let mix = |a: f64, b: f64| (b - a).mul_add(part, a);
            outline.push(camera.vertex(
                std::array::from_fn(|axis| mix(view[axis], next_view[axis])),
                std::array::from_fn(|axis| mix(normal[axis], next_normal[axis])),
                std::array::from_fn(|axis| mix(uv[axis], next_uv[axis])),
                config.zoom,
            ));
        }
    }
    (2..outline.len())
        .map(|last| [outline[0], outline[last - 1], outline[last]])
        .collect()
}

fn surface_triangles(
    mesh: &EvaluatedMesh<'_>,
    bounds: Bounds,
    material_offset: usize,
    config: &Config,
) -> Vec<Triangle> {
    let vertices = surface_vertices(mesh, bounds, config);
    let camera = RasterCamera::new(bounds, config);
    mesh.triangles
        .iter()
        .zip(mesh.material_indices)
        .flat_map(|(&indices, &material)| {
            let corners = indices.map(|index| vertices[index as usize]);
            let pieces = match corners {
                [Some(a), Some(b), Some(c)] => vec![[a, b, c]],
                [None, None, None] => Vec::new(),
                _ => clipped_vertices(mesh, indices, &camera, config),
            };
            pieces
                .into_iter()
                .map(move |piece| (indices, material, piece))
        })
        .filter_map(|(indices, material, piece)| {
            let slot = material_offset + material as usize;
            let mut triangle = Triangle::new(
                piece,
                if config.view == View::Material {
                    mesh.material_colors
                        .get(material as usize)
                        .copied()
                        .flatten()
                        .unwrap_or_else(|| {
                            COLORS[slot % COLORS.len()].map(super::glb::srgb_to_linear)
                        })
                } else {
                    mesh.material_colors
                        .get(material as usize)
                        .copied()
                        .flatten()
                        .map_or(COLORS[slot % COLORS.len()], |color| {
                            color.map(super::glb::linear_to_srgb)
                        })
                },
                slot,
            )?;
            if config.view != View::Wire
                && triangle.faces_away() != mesh.mirrored
                && config.textures.single_sided(slot)
            {
                return None;
            }
            if config.view == View::Material && config.textures.has_normal_map(slot) {
                triangle.tangents = super::bake::TangentFrame::new(
                    indices.map(|index| mesh.positions[index as usize]),
                    indices.map(|index| mesh.uvs[index as usize]),
                );
            }
            Some(triangle)
        })
        .collect()
}

fn uv_segments(mesh: &EvaluatedMesh<'_>, config: &Config) -> Vec<Segment> {
    let mut min: ScreenPoint = [0.0, 0.0];
    let mut max: ScreenPoint = [1.0, 1.0];
    for point in mesh.uvs {
        for axis in 0..2 {
            min[axis] = min[axis].min(point[axis]);
            max[axis] = max[axis].max(point[axis]);
        }
    }
    let width = f64::from(config.width);
    let height = f64::from(config.height);
    let scale = 0.83 * (width / (max[0] - min[0])).min(height / (max[1] - min[1])) * config.zoom;
    let center: ScreenPoint = std::array::from_fn(|axis| (min[axis] + max[axis]) * 0.5);
    let points: Vec<ScreenPoint> = mesh
        .uvs
        .iter()
        .map(|uv| {
            [
                width * 0.5 + (uv[0] - center[0]) * scale,
                height * 0.5 - (uv[1] - center[1]) * scale,
            ]
        })
        .collect();
    let mut unique = std::collections::HashSet::new();
    let mut segments = Vec::new();
    for triangle in mesh.triangles {
        let [a, b, c] = triangle.map(|index| points[index as usize]);
        for (a, b) in [(a, b), (b, c), (c, a)] {
            let a_key = a.map(f64::to_bits);
            let b_key = b.map(f64::to_bits);
            let key = if a_key <= b_key {
                (a_key, b_key)
            } else {
                (b_key, a_key)
            };
            if unique.insert(key)
                && let Some(segment) = Segment::new(a, b)
            {
                segments.push(segment);
            }
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;

    const FRONT: &str = concat!(
        "v -2 -2 1\nv 2 -2 1\nv 2 2 1\nv -2 2 1\n",
        "vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\n",
        "f 1/1/1 2/2/1 3/3/1 4/4/1\n",
    );
    const REAR: &str = "v -2 -2 -1\nv 2 -2 -1\nv 2 2 -1\nv -2 2 -1\nusemtl rear\n";

    fn options() -> SculptRenderOptions {
        SculptRenderOptions {
            width: 109,
            height: 97,
            yaw: 0.0,
            pitch: 0.0,
            ..Default::default()
        }
    }

    fn decoded(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut buffer = vec![0; decoder.output_buffer_size().unwrap()];
        let frame = decoder.next_frame(&mut buffer).unwrap();
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        (frame.width, frame.height, buffer)
    }

    fn pixel(image: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let offset = ((width * y + x) * 4) as usize;
        image[offset..offset + 4].try_into().unwrap()
    }

    #[test]
    fn shaded_sculpt_png_has_expected_light_antialiasing_and_background() {
        let mesh = Document::from_obj(FRONT.as_bytes()).unwrap();
        let mut opts = options();
        opts.zoom = 1.017;
        let png = mesh.render_mesh_png(&opts).unwrap();
        assert_eq!(png, mesh.render_mesh_png(&opts).unwrap());
        let (width, height, pixels) = decoded(&png);
        assert_eq!((width, height), (109, 97));
        assert_eq!(pixel(&pixels, width, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, width, 54, 48), [69, 92, 103, 255]);
        assert!(
            pixels
                .chunks_exact(4)
                .any(|pixel| (1..255).contains(&pixel[3]))
        );
        opts.background = "#123fA0".into();
        let (_, _, composited) = decoded(&mesh.render_mesh_png(&opts).unwrap());
        assert_eq!(pixel(&composited, width, 0, 0), [0x12, 0x3f, 0xa0, 255]);
        assert_eq!(pixel(&composited, width, 54, 48), [69, 92, 103, 255]);
        assert!(composited.chunks_exact(4).all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn both_cameras_occlude_hidden_faces_and_their_wires() {
        let first = format!("{FRONT}{REAR}f 5/1/1 6/2/1 7/3/1 8/4/1\n");
        let second = format!("{FRONT}{REAR}f 6/2/1 7/3/1 8/4/1 5/1/1\n");
        let first = Document::from_obj(first.as_bytes()).unwrap();
        let second = Document::from_obj(second.as_bytes()).unwrap();
        let mut opts = options();
        for projection in ["ortho", "perspective"] {
            opts.projection = projection.into();
            for view in ["shaded", "wire"] {
                opts.view = view.into();
                let left = first.render_mesh_png(&opts).unwrap();
                let right = second.render_mesh_png(&opts).unwrap();
                assert_eq!(left, right, "{view} {projection}");
                let (width, _, pixels) = decoded(&left);
                let at_center = pixel(&pixels, width, 54, 48);
                assert!(at_center[3] > 0);
                if view == "wire" {
                    assert_eq!(at_center[..3], [158, 217, 240]);
                    assert_eq!(pixel(&pixels, width, 49, 31), [0; 4]);
                }
            }
        }
    }

    fn room() -> Document {
        let mut document = Document::new(20, 20).unwrap();
        let wall = |id: &str, size: [f64; 3], [x, y, z]: Point| {
            json!({"action":"create_primitive","id":id,"name":id,
                "primitive":{"kind":"box","width":size[0],"height":size[1],"depth":size[2]},
                "local":[[1,0,0,x],[0,1,0,y],[0,0,1,z]]})
        };
        document
            .edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
                wall("floor", [10.0, 0.2, 10.0], [0.0, -0.1, 0.0]),
                wall("roof", [10.0, 0.2, 10.0], [0.0, 4.1, 0.0]),
                wall("left", [0.2, 4.0, 10.0], [-5.1, 2.0, 0.0]),
                wall("right", [0.2, 4.0, 10.0], [5.1, 2.0, 0.0]),
                wall("back", [10.0, 4.0, 0.2], [0.0, 2.0, -5.1]),
                wall("front", [10.0, 4.0, 0.2], [0.0, 2.0, 5.1]),
                wall("post", [0.4, 2.0, 0.4], [0.0, 1.0, 0.0])]}})])
            .unwrap();
        document
    }

    fn seen_from(from: Point, look_at: Point) -> SculptRenderOptions {
        SculptRenderOptions {
            projection: "perspective".into(),
            view: "color".into(),
            eye: Some(Eye {
                from,
                look_at,
                fov: 50.0,
            }),
            ..options()
        }
    }

    #[test]
    fn a_camera_stands_inside_the_scene() {
        let room = room();
        let mut options = seen_from([3.0, 1.5, 2.0], [0.0, 1.0, 0.0]);
        for view in ["color", "material", "ink"] {
            options.view = view.into();
            let (width, _, pixels) = decoded(&room.render_mesh_png(&options).unwrap());
            assert!(
                pixels.chunks_exact(4).all(|pixel| pixel[3] == 255),
                "{view}"
            );
            assert_ne!(pixel(&pixels, width, 54, 48), pixel(&pixels, width, 5, 48));
        }
        // The traced picture shows the same place.
        options.view = "material".into();
        let traced = SculptPathOptions {
            camera: options.clone(),
            samples: 1,
            bounces: 1,
            ..SculptPathOptions::default()
        };
        let (png, _) = room
            .render_sculpt_path(&traced, |_, _| {}, || false)
            .unwrap();
        assert!(decoded(&png).2.chunks_exact(4).all(|pixel| pixel[3] == 255));

        options.eye.as_mut().unwrap().look_at = [3.0, 1.5, 2.0];
        let error = room.render_mesh_png(&options).unwrap_err();
        assert!(error.contains("where it stands"), "{error}");
    }

    #[test]
    fn a_copied_camera_shows_the_same_place_in_another_scene() {
        let room = room();
        let mut post = room.clone();
        let walls = ["floor", "roof", "left", "right", "back", "front"];
        let remove = walls.map(|id| json!({"action":"remove","id":id}));
        post.edit(&[json!({"op":"sculpt_scene","edit":{"operations":remove}})])
            .unwrap();
        post.edit(&[
            json!({"op":"sculpt_camera","edit":{"action":"add","name":"Post","fields":{
                "projection":"perspective","yaw":30,"pitch":10,"zoom":1.4,"target":[0.1,0.3,0]}}}),
        ])
        .unwrap();
        let mut both = room.clone();
        both.edit(&[post.copy_sculpt_camera("Post", "Same").unwrap()])
            .unwrap();
        let shot = |document: &Document, camera: &str| {
            let options = SculptRenderOptions {
                view: "color".into(),
                camera: Some(camera.into()),
                width: 109,
                height: 97,
                ..SculptRenderOptions::default()
            };
            decoded(&document.render_mesh_png(&options).unwrap()).2
        };
        // Of all that this camera sees in the room, only the post has its color.
        let [alone, inside] = [shot(&post, "Post"), shot(&both, "Same")];
        let color = pixel(&inside, 109, 54, 48);
        let differs = alone
            .chunks_exact(4)
            .zip(inside.chunks_exact(4))
            .filter(|(alone, inside)| (alone[3] == 255) != (*inside == color))
            .count();
        let covered = alone
            .chunks_exact(4)
            .filter(|pixel| pixel[3] == 255)
            .count();
        assert!(covered > 500, "{covered}");
        assert!(differs < covered / 10, "{differs} of {covered}");
    }

    #[test]
    fn camera_keys_move_in_the_scene_and_come_with_a_copy() {
        let mut document = room();
        let camera = |edit: serde_json::Value| json!({"op":"sculpt_camera","edit":edit});
        let eye = |x: f64| json!({"eye":{"from":[x,1.5,3],"look_at":[0,1,0]}});
        document
            .edit(&[
                json!({"op":"set_timeline","fps":24,"frames":21}),
                camera(json!({"action":"add","name":"Walk","fields":eye(-2.0)})),
                camera(json!({"action":"set","name":"Walk","fields":eye(-2.0),"frame":0})),
                camera(json!({"action":"set","name":"Walk","fields":eye(2.0),"frame":20})),
            ])
            .unwrap();
        let mut moving = seen_from([0.0, 1.5, 3.0], [0.0, 1.0, 0.0]);
        moving.eye.as_mut().unwrap().fov = 40.0;
        let middle = document.render_mesh_png(&moving).unwrap();
        let at = |document: &Document, name: &str| {
            let options = SculptRenderOptions {
                view: "color".into(),
                camera: Some(name.into()),
                frame: Some(10),
                width: 109,
                height: 97,
                ..SculptRenderOptions::default()
            };
            document.render_mesh_png(&options).unwrap()
        };
        assert_eq!(at(&document, "Walk"), middle);

        let mut other = room();
        other
            .edit(&[
                json!({"op":"set_timeline","fps":24,"frames":21}),
                document.copy_sculpt_camera("Walk", "Walk").unwrap(),
            ])
            .unwrap();
        assert_eq!(at(&other, "Walk"), middle);
        let shown = other.sculpt_cameras();
        assert_eq!(shown["cameras"][0]["key_frames"], json!([0, 20]));
        assert_eq!(shown["cameras"][0]["pose"].get("yaw"), None);

        for (edit, expected) in [
            (
                json!({"action":"set","name":"Walk","frame":5,"fields":{"yaw":20}}),
                "must all use",
            ),
            (
                json!({"action":"add","name":"B","fields":{"eye":{"from":[0,1,0]}}}),
                "both places",
            ),
            (
                json!({"action":"add","name":"B","fields":{"projection":"ortho",
                    "eye":{"from":[0,1,0],"look_at":[1,1,0]}}}),
                "needs perspective",
            ),
        ] {
            let error = other.clone().edit(&[camera(edit)]).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn perspective_changes_framing_and_mesh_rotation_changes_render() {
        let mut model = Document::from_obj(FRONT.as_bytes()).unwrap();
        let mut opts = options();
        let ortho = model.render_mesh_png(&opts).unwrap();
        opts.projection = "perspective".into();
        let perspective = model.render_mesh_png(&opts).unwrap();
        assert_ne!(ortho, perspective);
        let opaque = |png: &[u8]| {
            decoded(png)
                .2
                .chunks_exact(4)
                .filter(|p| p[3] == 255)
                .count()
        };
        assert!(opaque(&perspective) > opaque(&ortho));
        model
            .edit(&[json!({"op":"set_mesh","rotate_y":55.0})])
            .unwrap();
        assert_ne!(perspective, model.render_mesh_png(&opts).unwrap());
    }

    #[test]
    fn uv_export_uses_layout_size_and_ignores_camera_rotation() {
        let mesh = Document::from_obj(FRONT.as_bytes()).unwrap();
        let mut options = SculptRenderOptions {
            view: "uv".into(),
            ..options()
        };
        let first = mesh.render_mesh_png(&options).unwrap();
        let (width, _, pixels) = decoded(&first);
        assert_eq!(pixel(&pixels, width, 0, 0), [0; 4]);
        assert_eq!(pixel(&pixels, width, 30, 21), [0; 4]);
        let left_edge = pixel(&pixels, width, 14, 42);
        assert_eq!(left_edge[..3], [0x8b, 0xd8, 0xee]);
        assert!(left_edge[3] > 0);
        options.projection = "perspective".into();
        options.yaw = 120.0;
        options.pitch = -90.0;
        assert_eq!(first, mesh.render_mesh_png(&options).unwrap());
        options.zoom = 0.5;
        assert_ne!(first, mesh.render_mesh_png(&options).unwrap());
    }

    #[test]
    fn textured_render_samples_mixed_tiles_and_orients_image_rows() {
        use super::super::{TexturePlacement, texture::tests::CROSS};

        let mut doc = Document::from_obj(CROSS).unwrap();
        let tile1 = encode_png(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        )
        .unwrap();
        let tile2 = encode_png(1, 1, vec![180, 30, 220, 255]).unwrap();
        doc.apply_texture(TexturePlacement::new(&tile1, "A", 1001).unwrap())
            .unwrap();
        doc.apply_texture(TexturePlacement::new(&tile2, "A", 1002).unwrap())
            .unwrap();
        let mut opts = SculptRenderOptions {
            width: 128,
            height: 128,
            view: "color".into(),
            ..options()
        };
        for projection in ["ortho", "perspective"] {
            opts.projection = projection.into();
            let (_, _, bytes) = decoded(&doc.render_mesh_png(&opts).unwrap());
            let x = if projection == "ortho" { 33 } else { 28 };
            assert_eq!(pixel(&bytes, 128, x, x), [255, 0, 0, 255]);
            assert_eq!(pixel(&bytes, 128, 58, x), [0, 255, 0, 255]);
            assert_eq!(pixel(&bytes, 128, x, 127 - x), [0, 0, 255, 255]);
            assert_eq!(pixel(&bytes, 128, 80, 68), [180, 30, 220, 255]);
        }
        opts.view = "shaded".into();
        let (_, _, shaded) = decoded(&doc.render_mesh_png(&opts).unwrap());
        let point = pixel(&shaded, 128, 80, 68);
        assert!(point[2] > point[0] && point[0] > point[1]);
        assert!(point[2] < 220);
        assert_eq!(point[3], 255);
    }

    #[test]
    fn scalar_views_sample_masked_channels_and_match_saved_history() {
        use crate::{EditBatch, ProjectEdit, ProjectFile};

        let obj = FRONT.replace("f 1/", "usemtl Sheet\nf 1/");
        let mesh = Document::from_obj(obj.as_bytes()).unwrap();
        let edit = [
            json!({"op":"create_texture","material":"Sheet","tile":1001,"width":2,"height":2,"background":"#e03491"}),
            json!({"op":"fill_texture_channel","material":"Sheet","tile":1001,"layer":"base","channel":"roughness","value":0.25}),
            json!({"op":"fill_texture_channel","material":"Sheet","tile":1001,"layer":"base","channel":"metallic","value":1}),
            json!({"op":"add_texture_mask","material":"Sheet","tile":1001,"layer":"base","background":"black"}),
        ];
        let directory = std::env::temp_dir().join(format!(
            "liris-test-material-preview-{}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let file = ProjectFile::new(directory.join("view.json"));
        file.create(mesh.clone()).unwrap();
        let masked = file
            .update(
                Some(0),
                ProjectEdit::Batch(EditBatch::try_from(edit.to_vec()).unwrap()),
            )
            .unwrap();
        let show = json!({"op":"set_texture_mask","material":"Sheet","tile":1001,"layer":"base","enabled":false});
        let shown = file
            .update(
                Some(1),
                ProjectEdit::Batch(EditBatch::try_from(vec![show]).unwrap()),
            )
            .unwrap();
        for projection in ["ortho", "perspective"] {
            for (view, default, value) in [("roughness", 128, 64), ("metallic", 0, 255)] {
                let opts = SculptRenderOptions {
                    projection: projection.into(),
                    view: view.into(),
                    ..options()
                };
                let render = |doc: &Document| decoded(&doc.render_mesh_png(&opts).unwrap()).2;
                let blank = render(&mesh);
                let visible = render(&shown.document);
                assert_eq!(render(&masked.document), blank);
                assert_eq!(
                    pixel(&blank, opts.width, 54, 48),
                    [default, default, default, 255]
                );
                assert_eq!(
                    pixel(&visible, opts.width, 54, 48),
                    [value, value, value, 255]
                );
                assert_eq!(pixel(&visible, opts.width, 0, 0), [0; 4]);
                assert!(
                    visible
                        .chunks_exact(4)
                        .zip(blank.chunks_exact(4))
                        .all(|(p, q)| p[3] == q[3])
                );
            }
        }
        let undo = file.update(Some(2), ProjectEdit::Undo).unwrap();
        let opts = SculptRenderOptions {
            view: "material".into(),
            ..options()
        };
        assert_eq!(
            undo.document.render_mesh_png(&opts).unwrap(),
            masked.document.render_mesh_png(&opts).unwrap()
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn material_lighting_distinguishes_smooth_rough_and_metallic() {
        let obj = FRONT.replace("f 1/", "usemtl Sheet\nf 1/");
        let mut mesh = Document::from_obj(obj.as_bytes()).unwrap();
        mesh.edit(&[
            json!({"op":"create_texture","material":"Sheet","tile":1001,"width":1,"height":1,"background":"#9d6030"}),
            json!({"op":"fill_texture_channel","material":"Sheet","tile":1001,"layer":"base","channel":"roughness","value":0.15}),
        ]).unwrap();
        for projection in ["ortho", "perspective"] {
            let opts = SculptRenderOptions {
                projection: projection.into(),
                view: "material".into(),
                ..options()
            };
            let render = |doc: &Document| doc.render_mesh_png(&opts).unwrap();
            let smooth = render(&mesh);
            assert_eq!(smooth, render(&mesh));
            let mut rough = mesh.clone();
            rough.edit(&[json!({"op":"fill_texture_channel","material":"Sheet","tile":1001,"layer":"base","channel":"roughness","value":0.9})]).unwrap();
            let mut metal = rough.clone();
            metal.edit(&[json!({"op":"fill_texture_channel","material":"Sheet","tile":1001,"layer":"base","channel":"metallic","value":1})]).unwrap();
            let at_center = |bytes: &[u8]| pixel(&decoded(bytes).2, opts.width, 54, 48);
            let matte = at_center(&render(&rough));
            let polished = at_center(&smooth);
            let metallic = at_center(&render(&metal));
            assert!(
                polished[0] > matte[0],
                "{projection}: {polished:?} vs {matte:?}"
            );
            assert_ne!(matte, metallic);
            assert!(metallic[0] > metallic[1] && metallic[1] > metallic[2]);
            assert_eq!(metallic[3], 255);
        }
    }

    #[test]
    fn sculpt_png_rejects_invalid_options_and_absent_mesh() {
        for opts in [
            SculptRenderOptions {
                width: 0,
                ..options()
            },
            SculptRenderOptions {
                height: 4097,
                ..options()
            },
            SculptRenderOptions {
                width: 4096,
                height: 4096,
                ..options()
            },
            SculptRenderOptions {
                yaw: f64::NAN,
                ..options()
            },
            SculptRenderOptions {
                pitch: -90.01,
                ..options()
            },
            SculptRenderOptions {
                zoom: f64::INFINITY,
                ..options()
            },
            SculptRenderOptions {
                background: "#+12345".into(),
                ..options()
            },
            SculptRenderOptions {
                view: "shadows".into(),
                ..options()
            },
            SculptRenderOptions {
                projection: "orthographic".into(),
                ..options()
            },
        ] {
            assert!(opts.validate().is_err());
        }
        assert!(
            SculptRenderOptions {
                width: 2048,
                height: 2048,
                ..options()
            }
            .validate()
            .is_ok()
        );
        assert!(
            Document::new(10, 10)
                .unwrap()
                .render_mesh_png(&options())
                .unwrap_err()
                .contains("no Sculpt mesh")
        );
        let doc = Document::from_obj(FRONT.as_bytes()).unwrap();
        let opts = SculptRenderOptions {
            width: 1,
            height: 1,
            ..options()
        };
        let (width, height, _) = decoded(&doc.render_mesh_png(&opts).unwrap());
        assert_eq!((width, height), (1, 1));
    }
}
