use serde::Serialize;

use super::{
    Bvh, Coverage, EvaluatedMesh, FaceFrame, SculptBakeOptions, UNCOVERED, check_cancel, dot,
    hemisphere_basis, interpolate, normal_sample, normalize, scale, sub,
};
use crate::sculpt::Mesh;

pub const SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE: f64 = 0.1;

#[derive(Clone, Copy, Debug)]
pub struct SculptBakeProjection {
    pub frontal: f64,
    pub rear: f64,
}

impl Default for SculptBakeProjection {
    fn default() -> Self {
        Self {
            frontal: SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE,
            rear: SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE,
        }
    }
}

impl SculptBakeProjection {
    pub(super) fn validate(self) -> Result<(), String> {
        let range = 0.0..=super::SCULPT_BAKE_MAX_DISTANCE;
        if !range.contains(&self.frontal)
            || !range.contains(&self.rear)
            || (self.frontal == 0.0 && self.rear == 0.0)
        {
            return Err("Detail bake distances must be between 0 and 4, with at least one positive distance".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SculptBakeCoverage {
    pub covered: u32,
    pub hits: u32,
    pub misses: u32,
    pub uncovered: u32,
}

pub(super) fn bake(
    mesh: &EvaluatedMesh<'_>,
    high: &Mesh,
    options: &SculptBakeOptions,
    coverage: &Coverage,
    out: &mut Vec<u8>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<SculptBakeCoverage, String> {
    // Both meshes use the evaluated target's frame; separately normalizing the source
    // would destroy the alignment and make projection distances meaningless.
    let center = mesh.bounds.center();
    let longest = (0..3)
        .map(|axis| mesh.bounds.max[axis] - mesh.bounds.min[axis])
        .fold(0.0_f64, f64::max);
    let normalize_position = |point| scale(sub(point, center), longest.recip());
    let positions: Vec<_> = mesh
        .positions
        .iter()
        .copied()
        .map(normalize_position)
        .collect();
    let high_positions: Vec<_> = high
        .positions
        .iter()
        .copied()
        .map(normalize_position)
        .collect();
    let mut scene = Bvh::from_triangles(&high.triangles, &high_positions, cancelled)?;
    let frames: Vec<_> = mesh
        .triangles
        .iter()
        .zip(&coverage.mapped)
        .map(|(indices, mapped)| {
            mapped.map(|_| {
                FaceFrame::new(
                    indices.map(|i| positions[i as usize]),
                    indices.map(|i| mesh.uvs[i as usize]),
                )
            })
        })
        .collect();
    let mut counts = SculptBakeCoverage::default();
    for (texel, &owner) in coverage.owner.iter().enumerate() {
        if texel.is_multiple_of(1024) {
            check_cancel(cancelled)?;
        }
        let mut normal = [0.0, 0.0, 1.0];
        if owner == UNCOVERED {
            counts.uncovered += 1;
        } else {
            counts.covered += 1;
            let index = owner as usize;
            let frame = frames[index].as_ref().expect("covered triangle");
            let triangle = mesh.triangles[index];
            let weights = coverage.weights(texel, index);
            let origin = interpolate(triangle.map(|i| positions[i as usize]), weights);
            let direction = normalize(interpolate(
                triangle.map(|i| mesh.normals[i as usize]),
                weights,
            ))
            .unwrap_or(frame.normal);
            let hit = scene.projection_hit(origin, direction, options.projection, cancelled)?;
            if let Some(hit) = hit {
                let triangle = high.triangles[hit.triangle as usize];
                let samples = triangle.map(|i| high.normals[i as usize]);
                let source = normalize(interpolate(samples, hit.weights)).unwrap_or_else(|| {
                    super::face_normal(triangle.map(|i| high_positions[i as usize]))
                });
                let (tangent, bitangent) = frame
                    .tangents
                    .basis(direction)
                    .unwrap_or_else(|| hemisphere_basis(direction));
                normal = [
                    dot(source, tangent),
                    dot(source, bitangent),
                    dot(source, direction),
                ];
                counts.hits += 1;
            } else {
                counts.misses += 1;
            }
        }
        for sample in normal.map(normal_sample) {
            out.extend_from_slice(&sample.to_be_bytes());
        }
    }
    Ok(counts)
}
