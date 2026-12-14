use crate::png_render::encode_png;

use super::{Document, EvaluatedMesh, Point, dot};

mod raster;
pub(super) mod texture;

use texture::Sampler;

use raster::{ScreenPoint, ScreenVertex, Segment, Triangle, rasterize};

/// Maximum width or height for a Sculpt PNG render.
pub const SCULPT_PNG_MAX_DIMENSION: u32 = 4096;
/// Maximum total pixels for a Sculpt PNG render.
pub const SCULPT_PNG_MAX_PIXELS: u64 = 4_194_304;

/// Camera and output settings for a Sculpt PNG render.
#[derive(Clone, Debug)]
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
    pub background: String,
}

impl Default for SculptRenderOptions {
    fn default() -> Self {
        Self {
            width: 960,
            height: 720,
            view: "shaded".into(),
            projection: "ortho".into(),
            yaw: 0.63_f64.to_degrees(),
            pitch: 0.38_f64.to_degrees(),
            zoom: 1.0,
            background: "transparent".into(),
        }
    }
}

impl SculptRenderOptions {
    /// Checks render settings without allocating a screen buffer or reading a mesh.
    pub fn validate(&self) -> Result<(), String> {
        self.config().map(|_| ())
    }

    fn config(&self) -> Result<Config, String> {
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
            "wire" => View::Wire,
            "uv" => View::Uv,
            _ => return Err("Sculpt PNG view must be shaded, color, wire or uv".into()),
        };
        let perspective = match self.projection.as_str() {
            "ortho" => false,
            "perspective" => true,
            _ => return Err("Sculpt PNG projection must be ortho or perspective".into()),
        };
        if !(-36_000.0..=36_000.0).contains(&self.yaw) {
            return Err(
                "Sculpt PNG yaw must be finite and between -36000 and 36000 degrees".into(),
            );
        }
        if !(-90.0..=90.0).contains(&self.pitch) {
            return Err("Sculpt PNG pitch must be finite and between -90 and 90 degrees".into());
        }
        if !(0.25..=12.0).contains(&self.zoom) {
            return Err("Sculpt PNG zoom must be finite and between 0.25 and 12".into());
        }
        let background = parse_background(&self.background)?;
        Ok(Config {
            width: self.width,
            height: self.height,
            view,
            perspective,
            yaw: self.yaw.rem_euclid(360.0).to_radians(),
            pitch: self.pitch.to_radians(),
            zoom: self.zoom,
            background,
            textures: Sampler::default(),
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
    Wire,
    Uv,
}

struct Config {
    width: u32,
    height: u32,
    view: View,
    perspective: bool,
    yaw: f64,
    pitch: f64,
    zoom: f64,
    background: [u8; 4],
    textures: Sampler,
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
        let mut config = options.config()?;
        let mesh = self.evaluated_mesh()?;
        if matches!(config.view, View::Shaded | View::Color) {
            config.textures = Sampler::load(self, &mesh)?;
        }
        let pixels = if config.view == View::Uv {
            rasterize(&uv_segments(&mesh, &config), &config)?
        } else {
            rasterize(&surface_triangles(&mesh, &config), &config)?
        };
        encode_png(config.width, config.height, pixels)
    }
}

fn surface_triangles(mesh: &EvaluatedMesh<'_>, config: &Config) -> Vec<Triangle> {
    let center = mesh.bounds.center();
    let half: Point =
        std::array::from_fn(|axis| mesh.bounds.max[axis] * 0.5 - mesh.bounds.min[axis] * 0.5);
    let radius = half[0].hypot(half[1]).hypot(half[2]);
    let radius = if radius > 0.0 { radius } else { 1.0 };
    let (sy, cy) = config.yaw.sin_cos();
    let (sp, cp) = config.pitch.sin_cos();
    let right = [cy, 0.0, -sy];
    let up = [-sy * sp, cp, -cy * sp];
    let toward_camera = [sy * cp, sp, cy * cp];
    let width = f64::from(config.width);
    let height = f64::from(config.height);
    let ortho = width.min(height) * 0.40 * config.zoom;
    let half_angle = 20.0_f64.to_radians();
    let distance = 1.1 / half_angle.sin();
    let focal = height * 0.5 / half_angle.tan() * config.zoom;
    let vertices: Vec<_> = mesh
        .positions
        .iter()
        .zip(&mesh.normals)
        .zip(mesh.uvs)
        .map(|((position, &normal), uv)| {
            let normalized = std::array::from_fn(|axis| (position[axis] - center[axis]) / radius);
            let toward = dot(normalized, toward_camera);
            let (scale, depth, inverse_distance) = if config.perspective {
                // The fitted bounding sphere is wholly in front of the eye at every orbit angle.
                let inverse_distance = (distance - toward).recip();
                (focal * inverse_distance, inverse_distance, inverse_distance)
            } else {
                (ortho, toward, 1.0)
            };
            ScreenVertex {
                point: [
                    width * 0.5 + dot(normalized, right) * scale,
                    height * 0.5 - dot(normalized, up) * scale,
                ],
                depth,
                weighted_normal: normal.map(|component| component * inverse_distance),
                weighted_uv: uv.map(|component| component * inverse_distance),
                inverse_distance,
            }
        })
        .collect();

    mesh.triangles
        .iter()
        .zip(mesh.material_indices)
        .filter_map(|(&indices, &material)| {
            Triangle::new(
                indices.map(|index| vertices[index as usize]),
                COLORS[material as usize % COLORS.len()],
                material as usize,
            )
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
