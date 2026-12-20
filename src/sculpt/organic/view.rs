use super::{MAX_SAMPLES, OrganicBrush, OrganicGesture, OrganicSample, OrganicStroke, OrganicView};
use crate::sculpt::{
    Bounds, Document, Mesh, MeshAsset, ObjPlacement, Point, dot, render::sculpt_fitted_bounds, sub,
};

const WIDTH: u32 = 480;
const HEIGHT: u32 = 360;
const MAX_PICK_WORK: usize = 36_000_000;

impl OrganicView {
    fn orbit(self) -> (f64, f64) {
        match self {
            Self::Front => (0.0, 0.0),
            Self::Right => (90.0, 0.0),
            Self::ThreeQuarter => (34.0, 23.0),
        }
    }
}

pub(super) fn image(mesh: &Mesh, orientation: OrganicView) -> Result<Vec<u8>, String> {
    let (digest, asset) = MeshAsset::new(mesh.clone())?;
    let mut proof = Document::new(WIDTH, HEIGHT)?;
    proof.apply_obj(ObjPlacement { digest, asset })?;
    let (yaw, pitch) = orientation.orbit();
    proof.render_mesh_png(&crate::SculptRenderOptions {
        width: WIDTH,
        height: HEIGHT,
        view: "shaded".into(),
        projection: "ortho".into(),
        yaw,
        pitch,
        zoom: 1.0,
        target: [0.0; 3],
        distance: 3.0,
        ..Default::default()
    })
}

struct Orbit {
    center: Point,
    right: Point,
    up: Point,
    forward: Point,
    radius: f64,
    scale: f64,
}

impl Orbit {
    fn new(mesh: &Mesh, view: OrganicView) -> Result<Self, String> {
        let bounds = Bounds::of(mesh.positions.iter().copied())?;
        let (center, radius) = sculpt_fitted_bounds(bounds);
        let (yaw, pitch) = view.orbit();
        let (sy, cy) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        Ok(Self {
            center,
            right: [cy, 0.0, -sy],
            up: [-sy * sp, cp, -cy * sp],
            forward: [sy * cp, sp, cy * cp],
            radius,
            scale: f64::from(WIDTH.min(HEIGHT)) * 0.4,
        })
    }

    fn project(&self, point: Point) -> [f64; 3] {
        let normalized = sub(point, self.center).map(|n| n / self.radius);
        [
            0.5 + dot(normalized, self.right) * self.scale / f64::from(WIDTH),
            0.5 - dot(normalized, self.up) * self.scale / f64::from(HEIGHT),
            dot(normalized, self.forward),
        ]
    }

    fn grab(&self, start: [f64; 2], end: [f64; 2]) -> Point {
        let x = (end[0] - start[0]) * f64::from(WIDTH) * self.radius / self.scale;
        let y = (start[1] - end[1]) * f64::from(HEIGHT) * self.radius / self.scale;
        std::array::from_fn(|i| self.right[i] * x + self.up[i] * y)
    }
}

pub(super) fn gesture(mesh: &Mesh, input: &OrganicGesture) -> Result<OrganicStroke, String> {
    input.profile.validate()?;
    if input.samples.is_empty()
        || input.samples.len() > MAX_SAMPLES
        || input.samples.iter().any(|sample| {
            sample.position.iter().any(|v| !(0.0..=1.0).contains(v)) || sample.pressure_bp > 10_000
        })
    {
        return Err("Use 1–128 normalized pointer samples with bounded pressure".into());
    }
    let orbit = Orbit::new(mesh, input.view)?;
    let projected: Vec<_> = mesh
        .positions
        .iter()
        .map(|&point| orbit.project(point))
        .collect();
    let mut profile = input.profile.clone();
    let samples = if matches!(&profile.brush, OrganicBrush::Grab { .. }) {
        let start = &input.samples[0];
        let last = input.samples.last().expect("validated samples");
        let anchor = pick(mesh, &projected, start.position)
            .ok_or("Start the Grab stroke on the visible mesh")?;
        profile.brush = OrganicBrush::Grab {
            offset: orbit.grab(start.position, last.position),
        };
        vec![OrganicSample {
            point: anchor,
            pressure_bp: start.pressure_bp,
        }]
    } else {
        if mesh.triangles.len().saturating_mul(input.samples.len()) > MAX_PICK_WORK {
            return Err(
                "Pointer capture exceeds the surface lookup work budget. Use a shorter gesture."
                    .into(),
            );
        }
        input
            .samples
            .iter()
            .filter_map(|sample| {
                pick(mesh, &projected, sample.position).map(|point| OrganicSample {
                    point,
                    pressure_bp: sample.pressure_bp,
                })
            })
            .collect()
    };
    if samples.is_empty() {
        return Err("The pointer gesture missed the visible mesh".into());
    }
    Ok(OrganicStroke {
        id: input.id.clone(),
        profile,
        samples,
    })
}

fn pick(mesh: &Mesh, projected: &[[f64; 3]], point: [f64; 2]) -> Option<Point> {
    let mut best = None;
    let mut closest = f64::NEG_INFINITY;
    for &triangle in &mesh.triangles {
        let [a, b, c] = triangle.map(|id| projected[id as usize]);
        let edge = |a: [f64; 3], b: [f64; 3], p: [f64; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let area = edge(a, b, [c[0], c[1]]);
        if area.abs() <= 1e-15 {
            continue;
        }
        let weights = [edge(b, c, point), edge(c, a, point), edge(a, b, point)].map(|w| w / area);
        if weights.iter().any(|&w| w < -1e-9) {
            continue;
        }
        let depth = weights
            .into_iter()
            .zip([a[2], b[2], c[2]])
            .map(|(w, d)| w * d)
            .sum::<f64>();
        if depth > closest {
            closest = depth;
            let [a, b, c] = triangle.map(|id| mesh.positions[id as usize]);
            best = Some(std::array::from_fn(|i| {
                a[i] * weights[0] + b[i] * weights[1] + c[i] * weights[2]
            }));
        }
    }
    best
}
