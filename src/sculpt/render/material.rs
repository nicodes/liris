use std::f64::consts::PI;

use super::{Config, ScreenPoint};
use crate::sculpt::{
    Point, dot,
    glb::{linear_to_srgb, srgb_to_linear},
    normalize,
};

const DISPLAY_STEPS: usize = 4096;

pub(super) struct Lighting {
    toward_camera: Point,
    right: Point,
    up: Point,
    center: ScreenPoint,
    inverse_focal_length: f64,
    lights: [Light; 3],
    pub(super) linear: [f64; 256],
    display: [f64; DISPLAY_STEPS + 1],
}

struct Light {
    direction: Point,
    strength: f64,
    orthographic_halfway: Point,
}

impl Lighting {
    pub(super) fn new(config: &Config) -> Self {
        let (sy, cy) = config.yaw.sin_cos();
        let (sp, cp) = config.pitch.sin_cos();
        let right = [cy, 0.0, -sy];
        let up = [-sy * sp, cp, -cy * sp];
        let toward_camera = [sy * cp, sp, cy * cp];
        let center = [
            f64::from(config.width) * 0.5,
            f64::from(config.height) * 0.5,
        ];
        let inverse_focal_length = if config.projection == super::Projection::Perspective {
            crate::sculpt::camera::half_view().tan() / (center[1] * config.zoom)
        } else {
            0.0
        };
        let lights = [
            ([0.0, 0.0, 1.0], 0.38),
            ([-0.52, 0.65, 0.56], 1.75),
            ([0.66, 0.4, -0.63], 0.65),
        ]
        .map(|([x, y, z], strength)| {
            let direction = std::array::from_fn(|axis| {
                right[axis] * x + up[axis] * y + toward_camera[axis] * z
            });
            let direction = normalize(direction).expect("nonzero studio light");
            Light {
                direction,
                strength,
                orthographic_halfway: halfway(toward_camera, direction),
            }
        });
        Self {
            toward_camera,
            right,
            up,
            center,
            inverse_focal_length,
            lights,
            linear: std::array::from_fn(|i| srgb_to_linear(i as f64 / 255.0)),
            display: std::array::from_fn(|i| linear_to_srgb(i as f64 / DISPLAY_STEPS as f64)),
        }
    }

    fn view_direction(&self, [x, y]: ScreenPoint) -> Point {
        if self.inverse_focal_length == 0.0 {
            return self.toward_camera;
        }
        // Reverse the camera ray through this subpixel. Its direction is
        // independent of the fragment's depth along the ray.
        let right = (self.center[0] - x) * self.inverse_focal_length;
        let up = (y - self.center[1]) * self.inverse_focal_length;
        normalize(std::array::from_fn(|axis| {
            self.toward_camera[axis] + self.right[axis] * right + self.up[axis] * up
        }))
        .unwrap_or(self.toward_camera)
    }

    pub(super) fn shade(
        &self,
        point: ScreenPoint,
        normal: Point,
        base: Point,
        [roughness, metallic]: [f64; 2],
        occlusion: f64,
    ) -> Point {
        let view = self.view_direction(point);
        let nv = dot(normal, view).clamp(1e-6, 1.0);
        let alpha_squared = roughness.clamp(0.11, 1.0).powi(4);
        let dielectric = 1.0 - metallic;
        let f0 = base.map(|base| 0.04 * dielectric + base * metallic);
        let mut radiance =
            base.map(|base| ((0.16 * dielectric + 0.08 * metallic) * base + 0.006) * occlusion);
        let view_mask = (nv * nv * (1.0 - alpha_squared) + alpha_squared).sqrt();
        for light in &self.lights {
            let nl = dot(normal, light.direction).clamp(0.0, 1.0);
            if nl <= 0.0 {
                continue;
            }
            let halfway = if self.inverse_focal_length == 0.0 {
                light.orthographic_halfway
            } else {
                halfway(view, light.direction)
            };
            let nh = dot(normal, halfway).clamp(0.0, 1.0);
            let vh = dot(view, halfway).clamp(0.0, 1.0);
            let fresnel_weight = (1.0 - vh).powi(5);
            let ggx = 1.0 + nh * nh * (alpha_squared - 1.0);
            let distribution = alpha_squared / (PI * ggx * ggx);
            let light_mask = (nl * nl * (1.0 - alpha_squared) + alpha_squared).sqrt();
            let specular = distribution * 0.5 / (nl * view_mask + nv * light_mask);
            for i in 0..3 {
                let fresnel = (1.0 - f0[i]).mul_add(fresnel_weight, f0[i]);
                let diffuse = (1.0 - fresnel) * dielectric * base[i] / PI;
                radiance[i] += (diffuse + fresnel * specular) * nl * light.strength;
            }
        }
        radiance.map(|value| {
            // Reinhard tone mapping keeps the brightest highlight finite.
            let value = value * 1.45;
            let position = value / (1.0 + value) * DISPLAY_STEPS as f64;
            let index = (position as usize).min(DISPLAY_STEPS - 1);
            let blend = position - index as f64;
            (self.display[index + 1] - self.display[index]).mul_add(blend, self.display[index])
        })
    }
}

// Inputs are finite unit vectors. For opposite directions the specular
// contribution is outside the visible hemisphere.
fn halfway(view: Point, light: Point) -> Point {
    let sum = std::array::from_fn(|i| view[i] + light[i]);
    let length_squared = dot(sum, sum);
    if length_squared > 0.0 {
        let inverse = length_squared.sqrt().recip();
        sum.map(|coordinate| coordinate * inverse)
    } else {
        [0.0; 3]
    }
}
