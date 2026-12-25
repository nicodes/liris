use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use super::{COLORS, Config, Projection, SculptRenderOptions, View, texture::Sampler};
use crate::{
    Document,
    png_render::encode_png,
    raster::decode_texture_png,
    sculpt::{
        Bounds, Point, Uv,
        bake::{
            TangentFrame,
            trace::{Bvh, Hit},
        },
        cross, dot,
        glb::{linear_to_srgb, srgb_to_linear},
        lighting::{
            Lamp, LampSource, LightSetup, TILE_HEIGHT, TILE_WIDTH, TileCheckpoint, TileWork,
            environment_uv,
        },
        normalize, sub,
    },
};

const MAX_CAMERA_SAMPLES: u64 = 4_194_304;
const OFFLINE_CAMERA_SAMPLES: u64 = 8_388_608;
const MAX_SAMPLES: u32 = 64;
const SUBTILE_WIDTH: u32 = TILE_WIDTH / 2;
const SUBTILE_HEIGHT: u32 = TILE_HEIGHT / 2;
const OFFLINE_SUBTILE_WORK: u64 = 16_000_000;
const OFFLINE_RENDER_WORK: u64 = 3_072_000_000;
const MAX_BOUNCES: u8 = 4;
const EPSILON: f64 = 1.0e-7;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SculptPathOptions {
    pub camera: SculptRenderOptions,
    pub samples: u32,
    pub bounces: u8,
    pub seed: u64,
    pub exposure: f64,
    pub tone_mapping: ToneMapping,
    /// Explicitly request the bounded offline tile scheduler.
    #[serde(skip_serializing_if = "is_interactive")]
    pub offline: bool,
}

fn is_interactive(offline: &bool) -> bool {
    !*offline
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToneMapping {
    #[default]
    Reinhard,
    Filmic,
}

impl Default for SculptPathOptions {
    fn default() -> Self {
        Self {
            camera: SculptRenderOptions {
                view: "material".into(),
                ..Default::default()
            },
            samples: 4,
            bounces: 2,
            seed: 0,
            exposure: 0.0,
            tone_mapping: ToneMapping::default(),
            offline: false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SculptPathReport {
    pub settings: SculptPathOptions,
    /// Resolved pose in degrees and mesh-relative units, independent of a saved camera name.
    pub effective_camera: SculptRenderOptions,
    pub projection: &'static str,
    pub frame_width: u32,
    pub frame_height: u32,
    pub triangles: usize,
    pub color_profile: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offline_work: Option<SculptOfflineWork>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SculptOfflineWork {
    pub traversal_units: u64,
    pub tiles: u32,
    pub reused_tiles: u32,
}

impl SculptPathOptions {
    fn material_camera(&self) -> SculptRenderOptions {
        SculptRenderOptions {
            view: "material".into(),
            ..self.camera.clone()
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.camera.view.as_str(), "shaded" | "material") {
            return Err("Sculpt path renders require the material view".into());
        }
        self.material_camera().validate()?;
        let budget = if self.offline {
            OFFLINE_CAMERA_SAMPLES
        } else {
            MAX_CAMERA_SAMPLES
        };
        let pixels = u64::from(self.camera.width) * u64::from(self.camera.height);
        let max_samples = (budget / pixels).min(u64::from(MAX_SAMPLES));
        if !(1..=MAX_SAMPLES).contains(&self.samples) {
            return Err(format!(
                "Sculpt path render samples is {}; allowed range is 1 to {MAX_SAMPLES}. Set samples to {} for this image size.",
                self.samples,
                u64::from(self.samples).clamp(1, max_samples),
            ));
        }
        if self.bounces > MAX_BOUNCES {
            return Err(format!(
                "Sculpt path render bounces is {}; maximum is {MAX_BOUNCES}. Set bounces to {MAX_BOUNCES}.",
                self.bounces,
            ));
        }
        if !(-8.0..=8.0).contains(&self.exposure) {
            return Err(format!(
                "Sculpt path render exposure is {}; allowed range is -8 to 8. Set exposure to 0.",
                self.exposure,
            ));
        }
        let camera_samples = pixels * u64::from(self.samples);
        if camera_samples > budget {
            return Err(format!(
                "Sculpt path render needs {camera_samples} camera samples ({} × {} pixels × {} samples per pixel); the limit is {budget}. Set samples to {max_samples} for this image size.",
                self.camera.width, self.camera.height, self.samples,
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct MaterialTriangle {
    points: [u32; 3],
    slot: usize,
    base: Point,
    /// Hidden where the ray meets this side: 1 for the front, -1 for the back.
    hidden_side: f64,
}

struct Geometry {
    positions: Vec<Point>,
    normals: Vec<Point>,
    uvs: Vec<Uv>,
    triangles: Vec<MaterialTriangle>,
    center: Point,
    radius: f64,
    materials: Sampler,
    /// Some triangles are open to some rays.
    has_openings: bool,
}

impl Geometry {
    fn new(document: &Document) -> Result<Self, String> {
        let objects = document.evaluated_sculpt_scene()?;
        let bounds = match document.sculpt_frame_bounds {
            Some(bounds) => bounds,
            None => Bounds::of(
                objects
                    .iter()
                    .flat_map(|(_, mesh)| [mesh.bounds.min, mesh.bounds.max]),
            )?,
        };
        let center = bounds.center();
        let scaled = sub(bounds.max, center);
        let radius = scaled[0].hypot(scaled[1]).hypot(scaled[2]).max(1e-12);
        let mut scene = Self {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            triangles: Vec::new(),
            center,
            radius,
            materials: Sampler::default(),
            has_openings: false,
        };
        let mut offset = 0;
        for (object, mesh) in objects {
            scene
                .materials
                .append(Sampler::load(document, object, &mesh, View::Material)?);
            let start = scene.positions.len() as u32;
            scene.positions.extend(
                mesh.positions
                    .iter()
                    .map(|position| sub(*position, center).map(|n| n / radius)),
            );
            scene.normals.extend_from_slice(&mesh.normals);
            scene.uvs.extend_from_slice(mesh.uvs);
            for (&points, &material) in mesh.triangles.iter().zip(mesh.material_indices) {
                let slot = offset + material as usize;
                let base = mesh
                    .material_colors
                    .get(material as usize)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| COLORS[slot % COLORS.len()].map(srgb_to_linear));
                scene.triangles.push(MaterialTriangle {
                    points: points.map(|i| i + start),
                    slot,
                    base,
                    hidden_side: match (scene.materials.single_sided(slot), mesh.mirrored) {
                        (false, _) => 0.0,
                        (true, false) => -1.0,
                        (true, true) => 1.0,
                    },
                });
            }
            offset += mesh.materials.len();
        }
        scene.has_openings = scene.triangles.iter().any(|triangle| {
            triangle.hidden_side != 0.0 || scene.materials.has_cutout(triangle.slot)
        });
        Ok(scene)
    }

    /// Whether a ray passes through the triangle where it meets it.
    fn is_open(&self, hit: &Hit, direction: Point) -> bool {
        let triangle = &self.triangles[hit.triangle as usize];
        if triangle.hidden_side != 0.0 {
            let [a, b, c] = triangle.points.map(|i| self.positions[i as usize]);
            // Positive where the ray meets the front.
            let side = -dot(cross(sub(b, a), sub(c, a)), direction);
            if side * triangle.hidden_side > 0.0 {
                return true;
            }
        }
        self.materials.has_cutout(triangle.slot)
            && self
                .materials
                .is_hole(triangle.slot, self.hit_uv(triangle, hit))
    }

    /// The first surface that the ray does not pass through.
    fn solid_hit(
        &self,
        bvh: &mut Bvh,
        origin: Point,
        direction: Point,
        limit: f64,
        ignored: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<Hit>, String> {
        let open = |hit: &Hit| self.has_openings && self.is_open(hit, direction);
        bvh.surface_hit(origin, direction, limit, ignored, &open, cancelled)
    }

    fn occluded(
        &self,
        bvh: &mut Bvh,
        origin: Point,
        direction: Point,
        limit: f64,
        ignored: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<bool, String> {
        let open = |hit: &Hit| self.has_openings && self.is_open(hit, direction);
        bvh.occluded(origin, direction, limit, ignored, &open, cancelled)
    }

    fn hit_uv(&self, triangle: &MaterialTriangle, hit: &Hit) -> Uv {
        let uvs = triangle.points.map(|i| self.uvs[i as usize]);
        std::array::from_fn(|axis| (0..3).map(|i| uvs[i][axis] * hit.weights[i]).sum())
    }

    fn position(&self, world: Point) -> Point {
        sub(world, self.center).map(|n| n / self.radius)
    }
}

struct Camera {
    right: Point,
    up: Point,
    toward: Point,
    config: Config,
}

impl Camera {
    fn new(config: Config) -> Self {
        let [right, up, toward] = super::camera_axes(config.yaw, config.pitch);
        Self {
            right,
            up,
            toward,
            config,
        }
    }

    fn ray(&self, x: f64, y: f64) -> (Point, Point) {
        let width = f64::from(self.config.width);
        let height = f64::from(self.config.height);
        let horizontal = x - width * 0.5;
        let vertical = height * 0.5 - y;
        let target = self.config.target;
        let toward = self.toward;
        let scale = super::camera_scale(self.config.projection, width, height) * self.config.zoom;
        let distance = match self.config.projection {
            Projection::Perspective => self.config.distance,
            Projection::Ortho => 3.0,
        };
        let shift: Point =
            std::array::from_fn(|i| (self.right[i] * horizontal + self.up[i] * vertical) / scale);
        let eye = std::array::from_fn(|i| toward[i].mul_add(distance, target[i]));
        if self.config.projection == Projection::Perspective {
            let direction =
                normalize(std::array::from_fn(|i| shift[i] - toward[i])).expect("camera direction");
            (eye, direction)
        } else {
            (
                std::array::from_fn(|i| eye[i] + shift[i]),
                toward.map(|n| -n),
            )
        }
    }
}

struct Sky {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    yaw: f64,
    strength: f64,
}

impl Sky {
    fn new(document: &Document, setup: &LightSetup) -> Result<Option<Self>, String> {
        let Some(environment) = &setup.environment else {
            return Ok(None);
        };
        let image = document
            .assets
            .image(&environment.asset)
            .ok_or("missing Sculpt environment image")?;
        Ok(Some(Self {
            width: image.width as usize,
            height: image.height as usize,
            pixels: decode_texture_png(&image.png)?,
            yaw: setup.environment_yaw,
            strength: setup.environment_strength,
        }))
    }

    fn sample(&self, direction: Point) -> Point {
        let [u, v] = environment_uv(direction, self.yaw);
        let x = u * self.width as f64 - 0.5;
        let y = (v * self.height as f64 - 0.5).clamp(0.0, (self.height - 1) as f64);
        let (left, top) = (x.floor() as i64, y.floor() as usize);
        let (fx, fy) = (x - x.floor(), y.fract());
        let texel = |x: i64, y: usize, channel: usize| {
            let wrapped = x.rem_euclid(self.width as i64) as usize;
            let index = (y.min(self.height - 1) * self.width + wrapped) * 4;
            let alpha = f64::from(self.pixels[index + 3]) / 255.0;
            alpha * srgb_to_linear(f64::from(self.pixels[index + channel]) / 255.0)
        };
        std::array::from_fn(|i| {
            let first = blend(texel(left, top, i), texel(left + 1, top, i), fx);
            let second = blend(texel(left, top + 1, i), texel(left + 1, top + 1, i), fx);
            self.strength * blend(first, second, fy)
        })
    }
}

fn blend(a: f64, b: f64, weight: f64) -> f64 {
    (b - a).mul_add(weight, a)
}

enum LightPosition {
    Infinite(Point),
    Local {
        position: Point,
        aim: Option<(Point, f64, f64)>,
    },
}

struct Light {
    position: LightPosition,
    radiance: Point,
    shadows: bool,
    scale: f64,
}

impl Light {
    fn new(geometry: &Geometry, lamp: &Lamp) -> Result<Self, String> {
        let position = match lamp.source {
            LampSource::Directional { position, target } => LightPosition::Infinite(
                normalize(sub(position, target)).ok_or("invalid directional light aim")?,
            ),
            LampSource::Point { position } => LightPosition::Local {
                position: geometry.position(position),
                aim: None,
            },
            LampSource::Spot {
                position,
                target,
                cone_degrees,
            } => LightPosition::Local {
                position: geometry.position(position),
                aim: Some((
                    normalize(sub(target, position)).ok_or("invalid spot light aim")?,
                    (cone_degrees * 0.5).to_radians().cos(),
                    (cone_degrees * 0.4).to_radians().cos(),
                )),
            },
        };
        Ok(Self {
            position,
            radiance: lamp.color.map(|n| n * lamp.intensity),
            shadows: lamp.shadows,
            scale: geometry.radius,
        })
    }

    fn sample(&self, origin: Point) -> Option<(Point, f64, Point)> {
        match self.position {
            LightPosition::Infinite(direction) => Some((direction, f64::INFINITY, self.radiance)),
            LightPosition::Local { position, aim } => {
                let vector = sub(position, origin);
                let distance = dot(vector, vector).sqrt();
                if distance <= EPSILON {
                    return None;
                }
                let direction = vector.map(|n| n / distance);
                let mut strength = (distance * self.scale).max(0.01).powi(-2);
                if let Some((aim, outer, inner)) = aim {
                    let alpha = ((-dot(aim, direction) - outer) / (inner - outer)).clamp(0.0, 1.0);
                    strength *= alpha * alpha * (3.0 - 2.0 * alpha);
                }
                (strength > 0.0).then(|| (direction, distance, self.radiance.map(|n| n * strength)))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Surface {
    normal: Point,
    base: Point,
    roughness: f64,
    metallic: f64,
}

impl Surface {
    fn distribution(self, nh: f64) -> f64 {
        let alpha2 = self.roughness.powi(4);
        let denominator = nh * nh * (alpha2 - 1.0) + 1.0;
        alpha2 / (PI * denominator * denominator)
    }

    fn brdf(self, view: Point, light: Point) -> (Point, f64, f64) {
        let Some(halfway) = normalize(std::array::from_fn(|i| view[i] + light[i])) else {
            return ([0.0; 3], 0.0, 0.0);
        };
        let nv = dot(self.normal, view).clamp(1e-6, 1.0);
        let nl = dot(self.normal, light).clamp(1e-6, 1.0);
        let nh = dot(self.normal, halfway).clamp(0.0, 1.0);
        let vh = dot(view, halfway).clamp(1e-6, 1.0);
        let alpha2 = self.roughness.powi(4);
        let nv_mask = (nv * nv * (1.0 - alpha2) + alpha2).sqrt();
        let nl_mask = (nl * nl * (1.0 - alpha2) + alpha2).sqrt();
        let distribution = self.distribution(nh);
        let specular = distribution * 0.5 / (nl * nv_mask + nv * nl_mask);
        let fresnel_weight = (1.0 - vh).powi(5);
        let rgb = self.base.map(|base| {
            let f0 = blend(0.04, base, self.metallic);
            let fresnel = blend(f0, 1.0, fresnel_weight);
            (1.0 - fresnel) * (1.0 - self.metallic) * base / PI + fresnel * specular
        });
        (rgb, nl, distribution * nh / (4.0 * vh))
    }

    fn sample(self, view: Point, random: &mut SampleSequence) -> Option<(Point, Point)> {
        let specular_chance = blend(0.25, 0.9, self.metallic);
        let specular = random.next() < specular_chance;
        let u = random.next();
        let phi = random.next() * TAU;
        let cos_theta = if specular {
            ((1.0 - u) / (1.0 + (self.roughness.powi(4) - 1.0) * u)).sqrt()
        } else {
            (1.0 - u).sqrt()
        };
        let p = hemisphere(self.normal, phi, cos_theta)?;
        let light = if specular {
            let twice = 2.0 * dot(view, p);
            std::array::from_fn(|i| p[i] * twice - view[i])
        } else {
            p
        };
        if dot(self.normal, light) <= 0.0 {
            return None;
        }
        let (brdf, nl, glossy_pdf) = self.brdf(view, light);
        let pdf = blend(nl / PI, glossy_pdf, specular_chance);
        Some((light, brdf.map(|n| n * nl / pdf)))
    }
}

fn hemisphere(normal: Point, phi: f64, cos_theta: f64) -> Option<Point> {
    let axis = if normal[1].abs() > 0.99 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let tangent = normalize(cross(axis, normal))?;
    let bitangent = cross(normal, tangent);
    let (sine, cosine) = phi.sin_cos();
    let radial = (1.0 - cos_theta * cos_theta).sqrt();
    normalize(std::array::from_fn(|i| {
        normal[i] * cos_theta + radial * (tangent[i] * cosine + bitangent[i] * sine)
    }))
}

struct SampleSequence(u64);

impl SampleSequence {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((value ^ (value >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Tracer<'a> {
    geometry: Geometry,
    bvh: Bvh,
    lights: Vec<Light>,
    sky: Option<Sky>,
    setup: &'a LightSetup,
}

impl<'a> Tracer<'a> {
    fn new(
        document: &'a Document,
        setup: &'a LightSetup,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, String> {
        let geometry = Geometry::new(document)?;
        let triangles: Vec<_> = geometry.triangles.iter().map(|tri| tri.points).collect();
        let bvh = Bvh::from_triangles(&triangles, &geometry.positions, cancelled)?;
        let lights = setup
            .lamps
            .iter()
            .map(|lamp| Light::new(&geometry, lamp))
            .collect::<Result<_, _>>()?;
        let sky = Sky::new(document, setup)?;
        Ok(Self {
            geometry,
            bvh,
            lights,
            sky,
            setup,
        })
    }

    fn trace(
        &mut self,
        origin: Point,
        direction: Point,
        bounces: u8,
        random: &mut SampleSequence,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<Point>, String> {
        let mut origin = origin;
        let mut direction = direction;
        let mut previous = u32::MAX;
        let mut radiance = [0.0; 3];
        let mut throughput = [1.0; 3];
        for depth in 0..=bounces {
            let Some(hit) = self.geometry.solid_hit(
                &mut self.bvh,
                origin,
                direction,
                f64::INFINITY,
                previous,
                cancelled,
            )?
            else {
                if depth == 0 && (!self.setup.environment_background || self.sky.is_none()) {
                    return Ok(None);
                }
                if let Some(sky) = &self.sky {
                    let sky = sky.sample(direction);
                    for i in 0..3 {
                        radiance[i] += throughput[i] * sky[i];
                    }
                }
                break;
            };
            let triangle = self.geometry.triangles[hit.triangle as usize];
            let points = triangle.points.map(|i| self.geometry.positions[i as usize]);
            let uvs = triangle.points.map(|i| self.geometry.uvs[i as usize]);
            let view = direction.map(|n| -n);
            let mut geometric =
                normalize(cross(sub(points[1], points[0]), sub(points[2], points[0])))
                    .ok_or("Sculpt ray hit a degenerate face")?;
            if dot(geometric, view) < 0.0 {
                geometric = geometric.map(|n| -n);
            }
            let mut normal = normalize(std::array::from_fn(|axis| {
                (0..3)
                    .map(|i| {
                        self.geometry.normals[triangle.points[i] as usize][axis] * hit.weights[i]
                    })
                    .sum()
            }))
            .unwrap_or(geometric);
            if dot(normal, geometric) < 0.0 {
                normal = normal.map(|n| -n);
            }
            let uv = self.geometry.hit_uv(&triangle, &hit);
            let material = self
                .geometry
                .materials
                .material(triangle.slot, uv, triangle.base);
            if let Some((mapped, tangent)) = material.normal.zip(TangentFrame::new(points, uvs)) {
                normal = tangent.perturb(normal, mapped);
                if dot(normal, geometric) <= 0.0 {
                    normal = geometric;
                }
            }
            let surface = Surface {
                normal,
                base: material.color,
                roughness: material.scalars[0].clamp(0.055, 1.0),
                metallic: material.scalars[1],
            };
            let position: Point = std::array::from_fn(|i| origin[i] + direction[i] * hit.distance);
            let shadow_origin = std::array::from_fn(|i| position[i] + geometric[i] * EPSILON);
            for i in 0..3 {
                radiance[i] += throughput[i]
                    * self.setup.ambient[i]
                    * surface.base[i]
                    * (1.0 - surface.metallic)
                    * material.ao;
            }
            for light in &self.lights {
                let Some((direction, distance, strength)) = light.sample(shadow_origin) else {
                    continue;
                };
                if dot(normal, direction) <= 0.0 || dot(geometric, direction) <= 0.0 {
                    continue;
                }
                if light.shadows
                    && self.geometry.occluded(
                        &mut self.bvh,
                        shadow_origin,
                        direction,
                        distance,
                        hit.triangle,
                        cancelled,
                    )?
                {
                    continue;
                }
                let (brdf, nl, _) = surface.brdf(view, direction);
                for i in 0..3 {
                    radiance[i] += throughput[i] * strength[i] * brdf[i] * nl;
                }
            }
            if depth == bounces {
                break;
            }
            let Some((next, weight)) = surface.sample(view, random) else {
                break;
            };
            if dot(geometric, next) <= 0.0 {
                break;
            }
            throughput = std::array::from_fn(|i| (throughput[i] * weight[i]).min(16.0));
            origin = shadow_origin;
            direction = next;
            previous = hit.triangle;
        }
        Ok(Some(radiance))
    }
}

fn display(rgb: Point, options: &SculptPathOptions) -> Point {
    let exposure = options.exposure.exp2();
    rgb.map(|linear| {
        let value = linear * exposure;
        let tone = match options.tone_mapping {
            ToneMapping::Reinhard => value / (1.0 + value),
            ToneMapping::Filmic => ((value * (2.51 * value + 0.03))
                / (value * (2.43 * value + 0.59) + 0.14))
                .clamp(0.0, 1.0),
        };
        linear_to_srgb(tone)
    })
}

impl Document {
    /// Renders a deterministic native PNG and reports the resolved camera projection.
    pub fn render_sculpt_path(
        &self,
        options: &SculptPathOptions,
        progress: impl FnMut(u32, u32),
        cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, SculptPathReport), String> {
        self.render_sculpt_path_with_checkpoint(options, None, progress, cancelled)
    }

    pub(crate) fn render_sculpt_path_with_checkpoint(
        &self,
        options: &SculptPathOptions,
        checkpoint: Option<&TileCheckpoint>,
        mut progress: impl FnMut(u32, u32),
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, SculptPathReport), String> {
        options.validate()?;
        let sampled;
        let document = if let Some(frame) = options.camera.frame {
            self.require_sculpt_physics_frame(frame)?;
            sampled = self.at_frame(frame)?;
            &sampled
        } else {
            self
        };
        document.with_sculpt_evaluation(|document| {
            document.render_sculpt_path_frame(options, checkpoint, &mut progress, &mut cancelled)
        })
    }

    fn render_sculpt_path_frame(
        &self,
        options: &SculptPathOptions,
        checkpoint: Option<&TileCheckpoint>,
        progress: &mut impl FnMut(u32, u32),
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, SculptPathReport), String> {
        if cancelled() {
            return Err("Sculpt path render cancelled".into());
        }
        let settings = options.material_camera();
        let pose = settings
            .camera
            .as_deref()
            .map(|name| self.camera_pose(name))
            .transpose()?;
        let mut config = settings.config(pose)?;
        let default = LightSetup::path_default();
        let setup = settings
            .lighting
            .as_deref()
            .map(|id| self.sculpt_light_setup(id))
            .transpose()?
            .unwrap_or(&default);
        let mut tracer = Tracer::new(self, setup, cancelled)?;
        config.aim(tracer.geometry.center, tracer.geometry.radius)?;
        let camera = Camera::new(config);
        tracer.geometry.materials.lighting =
            Some(Box::new(super::material::Lighting::new(&camera.config)));
        let [width, height] = [camera.config.width, camera.config.height];
        let (pixels, offline_work) = if options.offline {
            let (pixels, report) = render_offline_tiles(
                &mut tracer,
                &camera,
                options,
                checkpoint,
                progress,
                cancelled,
            )?;
            (pixels, Some(report))
        } else {
            let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
            for y in 0..height {
                if cancelled() {
                    return Err("Sculpt path render cancelled".into());
                }
                for x in 0..width {
                    pixels.extend_from_slice(&render_pixel(
                        &mut tracer,
                        &camera,
                        options,
                        x,
                        y,
                        cancelled,
                    )?);
                }
                progress(y + 1, height);
            }
            (pixels, None)
        };
        if options.offline && cancelled() {
            return Err("Sculpt offline render cancelled".into());
        }
        let effective_camera = pose.map_or_else(
            || settings.clone(),
            |saved| SculptRenderOptions {
                camera: None,
                projection: saved.projection.as_str().into(),
                yaw: saved.yaw,
                pitch: saved.pitch,
                zoom: saved.zoom,
                target: saved.target,
                distance: saved.distance,
                eye: saved.eye,
                ..settings.clone()
            },
        );
        let report = SculptPathReport {
            effective_camera,
            settings: SculptPathOptions {
                camera: settings,
                ..options.clone()
            },
            projection: camera.config.projection.as_str(),
            frame_width: width,
            frame_height: height,
            triangles: tracer.geometry.triangles.len(),
            color_profile: "sRGB",
            offline_work,
        };
        Ok((encode_png(width, height, pixels)?, report))
    }
}

fn render_pixel(
    tracer: &mut Tracer<'_>,
    camera: &Camera,
    options: &SculptPathOptions,
    x: u32,
    y: u32,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<[u8; 4], String> {
    let width = camera.config.width;
    let mut color = [0.0; 3];
    let mut hits = 0;
    let mut random = SampleSequence(
        options.seed
            ^ (u64::from(y) * u64::from(width) + u64::from(x)).wrapping_mul(0xd1342543de82ef95),
    );
    for _ in 0..options.samples {
        let [dx, dy] = if options.samples == 1 {
            [0.5; 2]
        } else {
            [random.next(), random.next()]
        };
        let (origin, direction) = camera.ray(f64::from(x) + dx, f64::from(y) + dy);
        if let Some(sample) =
            tracer.trace(origin, direction, options.bounces, &mut random, cancelled)?
        {
            for i in 0..3 {
                color[i] += sample[i];
            }
            hits += 1;
        }
    }
    let alpha = f64::from(hits) / f64::from(options.samples);
    let background = camera.config.background;
    let bg_alpha = f64::from(background[3]) / 255.0;
    let total_alpha = alpha + (1.0 - alpha) * bg_alpha;
    let rgb = display(color.map(|n| n / f64::from(hits.max(1))), options);
    let mut pixel = [0; 4];
    for (i, channel) in pixel[..3].iter_mut().enumerate() {
        let sum = rgb[i] * alpha + (1.0 - alpha) * f64::from(background[i]) / 255.0 * bg_alpha;
        *channel = if total_alpha > 0.0 {
            (255.0 * sum / total_alpha).round() as u8
        } else {
            0
        };
    }
    pixel[3] = (255.0 * total_alpha).round() as u8;
    Ok(pixel)
}

fn render_offline_tiles(
    tracer: &mut Tracer<'_>,
    camera: &Camera,
    options: &SculptPathOptions,
    checkpoint: Option<&TileCheckpoint>,
    progress: &mut impl FnMut(u32, u32),
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(Vec<u8>, SculptOfflineWork), String> {
    let [width, height] = [camera.config.width, camera.config.height];
    let columns = width.div_ceil(TILE_WIDTH);
    let tiles = columns * height.div_ceil(TILE_HEIGHT);
    let mut pixels = vec![0; width as usize * height as usize * 4];
    let mut traversal_units = 0;
    let mut reused_tiles = 0;
    for id in 0..tiles {
        if cancelled() {
            return Err("Sculpt offline render cancelled".into());
        }
        let x = id % columns * TILE_WIDTH;
        let y = id / columns * TILE_HEIGHT;
        let tile_width = TILE_WIDTH.min(width - x);
        let tile_height = TILE_HEIGHT.min(height - y);
        let len = (tile_width * tile_height * 4) as usize;
        let regions = subtile_regions(tile_width, tile_height);
        let allowance = OFFLINE_RENDER_WORK - traversal_units;
        let saved = checkpoint
            .map(|checkpoint| checkpoint.load(id, len))
            .transpose()?
            .flatten();
        let (rgba, work) = if let Some((rgba, counts)) = saved {
            let work = checkpoint_work(id, regions, counts, allowance)?;
            reused_tiles += 1;
            (rgba, work)
        } else {
            let mut rgba = vec![0; len];
            let counts = render_subtiles(id, regions, allowance, |region, budget| {
                tracer.bvh.reset_traversal_budget(budget);
                for row in region.y..region.y + region.height {
                    if cancelled() {
                        return Err("Sculpt offline render cancelled".into());
                    }
                    for col in region.x..region.x + region.width {
                        let pixel = render_pixel(tracer, camera, options, x + col, y + row, cancelled)
                            .map_err(|error| {
                                if error.contains("ray traversal work budget") {
                                    if budget < OFFLINE_SUBTILE_WORK {
                                        "Sculpt offline render exhausted its total traversal budget".into()
                                    } else {
                                        format!("Sculpt offline tile {id} exceeded its subtile traversal budget")
                                    }
                                } else { error }
                            })?;
                        let offset = ((row * tile_width + col) * 4) as usize;
                        rgba[offset..offset + 4].copy_from_slice(&pixel);
                    }
                }
                Ok(budget - tracer.bvh.remaining_traversal_budget())
            })?;
            if let Some(checkpoint) = checkpoint {
                checkpoint.save(id, counts, &rgba)?;
            }
            (rgba, counts.into_iter().sum())
        };
        traversal_units += work;
        for (row, rgba) in rgba.chunks_exact(tile_width as usize * 4).enumerate() {
            let start = ((y as usize + row) * width as usize + x as usize) * 4;
            pixels[start..start + rgba.len()].copy_from_slice(rgba);
        }
        progress(id + 1, tiles);
    }
    Ok((
        pixels,
        SculptOfflineWork {
            traversal_units,
            tiles,
            reused_tiles,
        },
    ))
}

#[derive(Clone, Copy)]
struct Subtile {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl Subtile {
    fn empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

fn subtile_regions(width: u32, height: u32) -> [Subtile; 4] {
    std::array::from_fn(|index| {
        let x = index as u32 % 2 * SUBTILE_WIDTH;
        let y = index as u32 / 2 * SUBTILE_HEIGHT;
        Subtile {
            x,
            y,
            width: width.saturating_sub(x).min(SUBTILE_WIDTH),
            height: height.saturating_sub(y).min(SUBTILE_HEIGHT),
        }
    })
}

fn checkpoint_work(
    id: u32,
    regions: [Subtile; 4],
    counts: TileWork,
    allowance: u64,
) -> Result<u64, String> {
    let invalid = || format!("Sculpt offline checkpoint tile {id} has invalid traversal work");
    let total = match counts {
        TileWork::Legacy(work) if (1..=OFFLINE_SUBTILE_WORK).contains(&work) => work,
        TileWork::Legacy(_) => return Err(invalid()),
        TileWork::Subtiles(work) => {
            for (region, units) in regions.into_iter().zip(work) {
                if region.empty() != (units == 0) || units > OFFLINE_SUBTILE_WORK {
                    return Err(invalid());
                }
            }
            work.into_iter().sum()
        }
    };
    if total > allowance {
        return Err("Sculpt offline render exhausted its total traversal budget".into());
    }
    Ok(total)
}

fn render_subtiles(
    id: u32,
    regions: [Subtile; 4],
    allowance: u64,
    mut render: impl FnMut(Subtile, u64) -> Result<u64, String>,
) -> Result<[u64; 4], String> {
    let mut work = [0; 4];
    let mut remaining = allowance;
    for (region, units) in regions.into_iter().zip(&mut work) {
        if region.empty() {
            continue;
        }
        if remaining == 0 {
            return Err("Sculpt offline render exhausted its total traversal budget".into());
        }
        let budget = remaining.min(OFFLINE_SUBTILE_WORK);
        *units = render(region, budget)?;
        if !(1..=budget).contains(units) {
            return Err(format!(
                "Sculpt offline tile {id} recorded invalid subtile work"
            ));
        }
        remaining -= *units;
    }
    Ok(work)
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    #[test]
    fn cli_diagnostic_for_path_render_limits_gives_a_valid_sample_count() {
        let mut options = SculptPathOptions {
            camera: SculptRenderOptions {
                width: 1920,
                height: 1080,
                ..Default::default()
            },
            samples: 8,
            ..Default::default()
        };
        let error = options.validate().unwrap_err();
        assert!(error.contains("16588800 camera samples"), "{error}");
        assert!(error.contains("limit is 4194304"), "{error}");
        assert!(error.contains("Set samples to 2"), "{error}");
        options.offline = true;
        let error = options.validate().unwrap_err();
        assert!(error.contains("limit is 8388608"), "{error}");
        assert!(error.contains("Set samples to 4"), "{error}");
        options.samples = 4;
        assert!(options.validate().is_ok());
        options.samples = 65;
        assert!(options.validate().unwrap_err().contains("range is 1 to 64"));
        options.samples = 4;
        options.bounces = 5;
        assert!(options.validate().unwrap_err().contains("Set bounces to 4"));
        options.bounces = 4;
        options.exposure = -9.0;
        assert!(
            options
                .validate()
                .unwrap_err()
                .contains("Set exposure to 0")
        );
    }

    #[test]
    fn dense_tile_accounts_for_each_complete_subtile_under_the_cumulative_limit() {
        let regions = subtile_regions(64, 32);
        let work = render_subtiles(248, regions, OFFLINE_RENDER_WORK, |_, allowance| {
            assert_eq!(allowance, OFFLINE_SUBTILE_WORK);
            Ok(12_000_000)
        })
        .unwrap();
        assert_eq!(work, [12_000_000; 4]);
        assert_eq!(
            checkpoint_work(248, regions, TileWork::Subtiles(work), OFFLINE_RENDER_WORK).unwrap(),
            48_000_000
        );

        let mut allowances = Vec::new();
        assert!(
            render_subtiles(248, regions, 30_000_000, |_, allowance| {
                allowances.push(allowance);
                Ok(allowance.min(12_000_000))
            })
            .unwrap_err()
            .contains("total traversal budget")
        );
        assert_eq!(allowances, [16_000_000, 16_000_000, 6_000_000]);
        assert!(checkpoint_work(248, regions, TileWork::Subtiles(work), 47_999_999).is_err());
    }

    #[test]
    fn legacy_and_clipped_tile_counters_preserve_their_bounds() {
        let regions = subtile_regions(48, 12);
        assert_eq!(
            checkpoint_work(
                9,
                regions,
                TileWork::Legacy(16_000_000),
                OFFLINE_RENDER_WORK
            )
            .unwrap(),
            16_000_000
        );
        assert!(
            checkpoint_work(
                9,
                regions,
                TileWork::Legacy(16_000_001),
                OFFLINE_RENDER_WORK
            )
            .is_err()
        );
        let clipped = render_subtiles(9, regions, 20_000_000, |region, _| {
            Ok(u64::from(region.width * region.height))
        })
        .unwrap();
        assert_eq!(clipped, [384, 192, 0, 0]);
        assert_eq!(
            checkpoint_work(9, regions, TileWork::Subtiles(clipped), 576).unwrap(),
            576
        );
        assert!(checkpoint_work(9, regions, TileWork::Subtiles([384, 192, 1, 0]), 577).is_err());
        assert!(
            checkpoint_work(
                9,
                regions,
                TileWork::Subtiles([16_000_001, 192, 0, 0]),
                OFFLINE_RENDER_WORK
            )
            .is_err()
        );
    }
}
