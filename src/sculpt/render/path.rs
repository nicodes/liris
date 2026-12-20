use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use super::{COLORS, Config, Projection, SculptRenderOptions, View, texture::Sampler};
use crate::{
    Document,
    png_render::encode_png,
    raster::decode_texture_png,
    sculpt::{
        Bounds, Point, Uv,
        bake::{TangentFrame, trace::Bvh},
        cross, dot,
        glb::{linear_to_srgb, srgb_to_linear},
        lighting::{Lamp, LampSource, LightSetup, environment_uv},
        normalize, sub,
    },
};

const MAX_CAMERA_SAMPLES: u64 = 4_194_304;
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
        if !(1..=64).contains(&self.samples)
            || self.bounces > MAX_BOUNCES
            || !(-8.0..=8.0).contains(&self.exposure)
            || u64::from(self.camera.width)
                * u64::from(self.camera.height)
                * u64::from(self.samples)
                > MAX_CAMERA_SAMPLES
        {
            return Err("Sculpt path render exceeds its sample, bounce, exposure or total pixel-sample limit".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct MaterialTriangle {
    points: [u32; 3],
    slot: usize,
    base: Point,
}

struct Geometry {
    positions: Vec<Point>,
    normals: Vec<Point>,
    uvs: Vec<Uv>,
    triangles: Vec<MaterialTriangle>,
    center: Point,
    radius: f64,
    materials: Sampler,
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
                });
            }
            offset += mesh.materials.len();
        }
        Ok(scene)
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
        let (sy, cy) = config.yaw.sin_cos();
        let (sp, cp) = config.pitch.sin_cos();
        Self {
            right: [cy, 0.0, -sy],
            up: [-sy * sp, cp, -cy * sp],
            toward: [sy * cp, sp, cy * cp],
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
        let (scale, distance) = match self.config.projection {
            Projection::Perspective => (
                height * 0.5 / 20.0_f64.to_radians().tan() * self.config.zoom,
                self.config.distance,
            ),
            Projection::Ortho => (width.min(height) * 0.4 * self.config.zoom, 3.0),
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
            let Some(hit) =
                self.bvh
                    .surface_hit(origin, direction, f64::INFINITY, previous, cancelled)?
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
            let uv =
                std::array::from_fn(|axis| (0..3).map(|i| uvs[i][axis] * hit.weights[i]).sum());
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
                    && self
                        .bvh
                        .surface_hit(shadow_origin, direction, distance, hit.triangle, cancelled)?
                        .is_some()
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
            document.render_sculpt_path_frame(options, &mut progress, &mut cancelled)
        })
    }

    fn render_sculpt_path_frame(
        &self,
        options: &SculptPathOptions,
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
        let camera = Camera::new(settings.config(pose)?);
        let default = LightSetup::path_default();
        let setup = settings
            .lighting
            .as_deref()
            .map(|id| self.sculpt_light_setup(id))
            .transpose()?
            .unwrap_or(&default);
        let mut tracer = Tracer::new(self, setup, cancelled)?;
        tracer.geometry.materials.lighting =
            Some(Box::new(super::material::Lighting::new(&camera.config)));
        let [width, height] = [camera.config.width, camera.config.height];
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            if cancelled() {
                return Err("Sculpt path render cancelled".into());
            }
            for x in 0..width {
                let mut color = [0.0; 3];
                let mut hits = 0;
                let mut random = SampleSequence(
                    options.seed
                        ^ (u64::from(y) * u64::from(width) + u64::from(x))
                            .wrapping_mul(0xd1342543de82ef95),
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
                for i in 0..3 {
                    let sum = rgb[i] * alpha
                        + (1.0 - alpha) * f64::from(background[i]) / 255.0 * bg_alpha;
                    pixels.push(if total_alpha > 0.0 {
                        (255.0 * sum / total_alpha).round() as u8
                    } else {
                        0
                    });
                }
                pixels.push((255.0 * total_alpha).round() as u8);
            }
            progress(y + 1, height);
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
        };
        Ok((encode_png(width, height, pixels)?, report))
    }
}
