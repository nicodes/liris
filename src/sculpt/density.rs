//! Opt-in, bounded OBJ import for higher-density Sculpt assets.
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{MeshAsset, ObjPlacement, obj};

pub const DENSE_OBJ_MAX_BYTES: usize = 24 * 1024 * 1024;
pub const DENSE_MAX_VERTICES: usize = 160_000;
pub const DENSE_MAX_TRIANGLES: usize = 256_000;
pub const DENSE_MEMORY_DEFAULT_MIB: usize = 224;
pub const DENSE_MEMORY_MIN_MIB: usize = 32;
pub const DENSE_MEMORY_MAX_MIB: usize = 256;
pub const DENSE_OBJ_EXPORT_MAX_BYTES: usize = 24 * 1024 * 1024;
const MIB: usize = 1024 * 1024;
const MAX_LINES: usize = 800_000;
const MAX_LINE_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy)]
pub(super) struct ObjLimits {
    pub bytes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub lines: usize,
}

pub(super) const DENSE_LIMITS: ObjLimits = ObjLimits {
    bytes: DENSE_OBJ_MAX_BYTES,
    vertices: DENSE_MAX_VERTICES,
    triangles: DENSE_MAX_TRIANGLES,
    lines: MAX_LINES,
};

#[derive(Clone, Debug, Serialize)]
pub struct DenseMeshEstimate {
    pub source_sha256: String,
    pub source_bytes: usize,
    pub positions: usize,
    pub texture_coordinates: usize,
    pub normals: usize,
    pub faces: usize,
    pub face_corners: usize,
    pub triangles: usize,
    pub maximum_render_vertices: usize,
    pub estimated_mesh_asset_bytes: usize,
    pub estimated_working_bytes: usize,
    pub requested_memory_bytes: usize,
    pub maximum_vertices: usize,
    pub maximum_triangles: usize,
    pub can_prepare: bool,
    pub reasons: Vec<String>,
}

pub struct PreparedDenseMesh {
    pub(super) placement: ObjPlacement,
    pub(super) object_id: String,
    pub(super) name: String,
    estimate: DenseMeshEstimate,
}

impl PreparedDenseMesh {
    pub fn estimate(&self) -> &DenseMeshEstimate {
        &self.estimate
    }

    pub fn prepare(
        source: &[u8],
        expected_digest: &str,
        object_id: String,
        name: String,
        memory_mib: usize,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Self, String> {
        if object_id.len() > 64 || !crate::valid_layer_id(&object_id) {
            return Err("Choose a stable dense mesh object ID of up to 64 bytes".into());
        }
        if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err("Dense mesh object names must contain 1–128 non-control bytes".into());
        }
        let estimate = preflight_dense_obj(source, memory_mib, &mut cancelled)?;
        if estimate.source_sha256 != expected_digest {
            return Err(
                "The dense OBJ changed since preflight. Review it again before importing.".into(),
            );
        }
        if !estimate.can_prepare {
            return Err(estimate.reasons.join("; "));
        }
        let mesh = obj::parse_with_limits(source, DENSE_LIMITS, &mut cancelled)?;
        check_cancel(&mut cancelled)?;
        let (digest, asset) = MeshAsset::new(mesh)?;
        check_cancel(&mut cancelled)?;
        Ok(Self {
            placement: ObjPlacement { digest, asset },
            object_id,
            name,
            estimate,
        })
    }

    pub fn object_id(&self) -> &str {
        &self.object_id
    }
}

/// Counts bounded records before building any mesh buffers. A passing estimate
/// still needs full OBJ validation and exact post-canonicalization counts.
pub fn preflight_dense_obj(
    bytes: &[u8],
    memory_mib: usize,
    mut cancelled: impl FnMut() -> bool,
) -> Result<DenseMeshEstimate, String> {
    if !(DENSE_MEMORY_MIN_MIB..=DENSE_MEMORY_MAX_MIB).contains(&memory_mib) {
        return Err(format!(
            "Choose a memory budget from {DENSE_MEMORY_MIN_MIB} to {DENSE_MEMORY_MAX_MIB} MiB"
        ));
    }
    if bytes.len() > DENSE_OBJ_MAX_BYTES {
        return Err(format!(
            "Dense OBJ exceeds the {DENSE_OBJ_MAX_BYTES}-byte upload limit"
        ));
    }
    let source = std::str::from_utf8(bytes).map_err(|_| "OBJ must be UTF-8")?;
    check_cancel(&mut cancelled)?;
    let mut positions = 0usize;
    let mut texture_coordinates = 0usize;
    let mut normals = 0usize;
    let mut faces = 0usize;
    let mut face_corners = 0usize;
    let mut triangles = 0usize;
    for (number, line) in source
        .trim_start_matches('\u{feff}')
        .split('\n')
        .enumerate()
    {
        if number % 1024 == 0 {
            check_cancel(&mut cancelled)?;
        }
        if number >= MAX_LINES || line.len() > MAX_LINE_BYTES {
            return Err(format!(
                "Dense OBJ exceeds the source line limit at line {}",
                number + 1
            ));
        }
        let clean = line.split('#').next().unwrap_or_default();
        let mut words = clean.split_whitespace();
        match words.next() {
            None => {}
            Some("v") => positions += 1,
            Some("vt") => texture_coordinates += 1,
            Some("vn") => normals += 1,
            Some("f") => {
                let corners = words.take(65).count();
                if !(3..=64).contains(&corners) {
                    return Err(format!(
                        "OBJ face at line {} needs 3–64 corners",
                        number + 1
                    ));
                }
                faces += 1;
                face_corners += corners;
                triangles += corners - 2;
            }
            Some("o" | "g" | "s" | "mtllib" | "usemtl") => {}
            Some(command) => {
                return Err(format!(
                    "Unsupported OBJ record {command:?} at line {}",
                    number + 1
                ));
            }
        }
    }
    let mut hash = Sha256::new();
    for block in bytes.chunks(64 * 1024) {
        check_cancel(&mut cancelled)?;
        hash.update(block);
    }
    let mut reasons = Vec::new();
    if positions < 3 || triangles == 0 {
        reasons.push("OBJ needs geometry with at least three positions and one triangle".into());
    }
    if positions.max(texture_coordinates).max(normals) > DENSE_MAX_VERTICES {
        reasons.push(format!(
            "A source vertex stream exceeds {DENSE_MAX_VERTICES} records"
        ));
    }
    if triangles > DENSE_MAX_TRIANGLES {
        reasons.push(format!(
            "Triangulated input exceeds {DENSE_MAX_TRIANGLES} triangles"
        ));
    }
    let maximum_render_vertices = triangles.saturating_mul(3).min(DENSE_MAX_VERTICES);
    let estimated_mesh_asset_bytes = (maximum_render_vertices * 64 + 256 * 132 + 22)
        .saturating_add(triangles.saturating_mul(16));
    let estimated_working_bytes = (bytes.len() + 16 * MIB)
        .saturating_add((positions + texture_coordinates + normals).saturating_mul(96))
        .saturating_add(maximum_render_vertices * 304)
        .saturating_add(triangles.saturating_mul(240));
    let requested_memory_bytes = memory_mib * MIB;
    if estimated_working_bytes > requested_memory_bytes {
        reasons.push(format!(
            "Estimated working storage is {} MiB. Raise the import budget or reduce the mesh.",
            estimated_working_bytes.div_ceil(MIB)
        ));
    }
    Ok(DenseMeshEstimate {
        source_sha256: format!("{:x}", hash.finalize()),
        source_bytes: bytes.len(),
        positions,
        texture_coordinates,
        normals,
        faces,
        face_corners,
        triangles,
        maximum_render_vertices,
        estimated_mesh_asset_bytes,
        estimated_working_bytes,
        requested_memory_bytes,
        maximum_vertices: DENSE_MAX_VERTICES,
        maximum_triangles: DENSE_MAX_TRIANGLES,
        can_prepare: reasons.is_empty(),
        reasons,
    })
}

pub(super) fn check_cancel(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        return Err("Dense mesh import was cancelled before publication".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, ProjectEdit, ProjectFile};

    const TRIANGLE: &[u8] = b"v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n";

    #[test]
    fn preflight_counts_and_pins_input_before_building_mesh_buffers() {
        let estimate = preflight_dense_obj(TRIANGLE, 32, || false).unwrap();
        assert!(estimate.can_prepare);
        assert_eq!(
            (
                estimate.positions,
                estimate.triangles,
                estimate.face_corners
            ),
            (3, 1, 3)
        );
        let invalid = preflight_dense_obj(b"v 0 0 0\nf 1 1\n", 32, || false);
        assert!(invalid.is_err());
        let wrong = PreparedDenseMesh::prepare(
            TRIANGLE,
            &"0".repeat(64),
            "dense".into(),
            "Dense".into(),
            32,
            || false,
        );
        assert!(wrong.err().unwrap().contains("changed"));
        assert!(
            preflight_dense_obj(TRIANGLE, 32, || true)
                .unwrap_err()
                .contains("cancelled")
        );
        let mut many = String::from("v 0 0 0\nv 2 0 0\nv 0 2 0\n");
        for _ in 0..90_000 {
            many.push_str("f 1 2 3 1\n");
        }
        let large = preflight_dense_obj(many.as_bytes(), 32, || false).unwrap();
        assert_eq!(large.triangles, 180_000);
        assert!(!large.can_prepare);
        assert!(
            large
                .reasons
                .iter()
                .any(|reason| reason.contains("working storage"))
        );
    }

    #[test]
    fn cancellation_at_publication_preserves_existing_scene_and_guarded_undo() {
        let root = std::env::temp_dir().join(format!("liris-density-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("scene.json");
        let project = ProjectFile::new(&path);
        let initial = project
            .create(Document::from_obj(TRIANGLE).unwrap())
            .unwrap();
        let estimate = preflight_dense_obj(TRIANGLE, 32, || false).unwrap();
        let requested = || {
            let plan = PreparedDenseMesh::prepare(
                TRIANGLE,
                &estimate.source_sha256,
                "dense".into(),
                "Dense".into(),
                32,
                || false,
            )
            .unwrap();
            ProjectEdit::SculptDense(Box::new(plan))
        };
        let bytes = std::fs::read(&path).unwrap();
        let mut checks = 0;
        let result = project.update_cancellable(initial.revision, requested(), || {
            checks += 1;
            checks == 3
        });
        assert!(result.err().unwrap().to_string().contains("cancelled"));
        assert_eq!(bytes, std::fs::read(&path).unwrap());
        assert!(!std::fs::read_dir(&root).unwrap().any(|entry| {
            entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|name| name == "tmp")
        }));
        let saved = project
            .update_cancellable(initial.revision, requested(), || false)
            .unwrap();
        let state = saved.document.inspect_sculpt_scene().unwrap();
        assert_eq!(state.active, Some("dense"));
        assert_eq!(state.objects.len(), 2);
        assert_eq!(
            project
                .read()
                .unwrap()
                .document
                .sculpt_object_mesh("dense")
                .unwrap()
                .triangles
                .len(),
            1
        );
        let undone = project
            .update(Some(saved.revision), ProjectEdit::Undo)
            .unwrap();
        assert_eq!(
            undone
                .document
                .inspect_sculpt_scene()
                .unwrap()
                .objects
                .len(),
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
