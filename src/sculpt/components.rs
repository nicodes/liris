//! Guarded, object-space component edits for Sculpt meshes.
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::{Document, Mesh, Point, clean_zero, scene::SceneBounds};

pub(super) mod operations;
pub(super) mod topology;

use topology::Topology;
pub use topology::TopologyCounts;

const MAX_SELECTION: usize = 256;

pub type VertexId = u32;
pub type FaceId = u32;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct EdgeId(pub [VertexId; 2]);

impl EdgeId {
    pub fn new(a: VertexId, b: VertexId) -> Self {
        Self([a.min(b), a.max(b)])
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    Vertices,
    Edges,
    Faces,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComponentSelection {
    Vertices { ids: Vec<VertexId> },
    Edges { ids: Vec<EdgeId> },
    Faces { ids: Vec<FaceId> },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentTarget {
    pub object: String,
    pub base_asset: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComponentOperation {
    MoveVertices { ids: Vec<VertexId>, offset: Point },
    ExtrudeFace { face: FaceId, distance: f64 },
    BevelEdge { edge: EdgeId, width: f64 },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentEdit {
    pub target: ComponentTarget,
    pub operation: ComponentOperation,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComponentDetails {
    Vertex {
        id: VertexId,
        position: Point,
    },
    Edge {
        id: EdgeId,
        endpoints: [Point; 2],
        faces: Vec<FaceId>,
    },
    Face {
        id: FaceId,
        boundary: Option<Vec<VertexId>>,
        normal: Point,
        material: String,
        triangles: usize,
    },
}

#[derive(Debug, Serialize)]
pub struct ComponentPage {
    pub target: ComponentTarget,
    pub topology: TopologyCounts,
    pub kind: ComponentKind,
    pub offset: usize,
    pub total: usize,
    pub items: Vec<ComponentDetails>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MaterialAssignment {
    pub material: String,
    pub before_triangles: usize,
    pub after_triangles: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct MovedVertex {
    pub before: VertexId,
    pub after: VertexId,
}

#[derive(Clone, Debug, Serialize)]
pub struct ComponentReport {
    pub target: ComponentTarget,
    pub selection: Vec<ComponentDetails>,
    pub before: TopologyCounts,
    pub after: TopologyCounts,
    pub moved_vertices: Vec<MovedVertex>,
    pub created_vertices: Vec<VertexId>,
    pub removed_vertices: Vec<VertexId>,
    pub affected_faces: Vec<FaceId>,
    pub materials: Vec<MaterialAssignment>,
    pub object_bounds: SceneBounds,
}

/// A validated candidate. The original pooled mesh identity is rechecked during application.
pub struct ComponentPlan {
    mesh: Mesh,
    report: ComponentReport,
}

impl ComponentPlan {
    pub fn report(&self) -> &ComponentReport {
        &self.report
    }
}

impl Document {
    /// Lists a bounded page of deterministic IDs tied to the current object-space mesh.
    pub fn sculpt_components(
        &self,
        object: &str,
        kind: ComponentKind,
        offset: usize,
        limit: usize,
    ) -> Result<ComponentPage, String> {
        if !(1..=MAX_SELECTION).contains(&limit) {
            return Err(format!("A page can contain 1–{MAX_SELECTION} components"));
        }
        let sculpt = self.sculpt_object_state(object)?;
        let mesh = &self.mesh_assets.get(&sculpt.asset)?.mesh;
        let topology = Topology::new(mesh);
        let (total, items) = topology.page(mesh, kind, offset, limit)?;
        Ok(ComponentPage {
            target: ComponentTarget {
                object: object.into(),
                base_asset: sculpt.asset.clone(),
            },
            topology: topology.counts(),
            kind,
            offset,
            total,
            items,
        })
    }

    /// Resolves a selection only on the exact mesh used to pick the component IDs.
    pub fn sculpt_component_selection(
        &self,
        target: &ComponentTarget,
        selection: &ComponentSelection,
    ) -> Result<Vec<ComponentDetails>, String> {
        let mesh = self.component_mesh(target)?;
        Topology::new(mesh).select(mesh, selection)
    }

    pub fn prepare_sculpt_components(&self, edit: &ComponentEdit) -> Result<ComponentPlan, String> {
        let mesh = self.component_mesh(&edit.target)?;
        let before = Topology::new(mesh);
        let topology_change = !matches!(&edit.operation, ComponentOperation::MoveVertices { .. });
        if topology_change {
            if before.nonmanifold_edges != 0 {
                return Err("Topology edits need consistently wound, manifold edges".into());
            }
            let sculpt = self.sculpt_object_state(&edit.target.object)?;
            if !sculpt.textures.is_empty() || !sculpt.mesh_maps.is_empty() {
                return Err("Extrude and bevel need an untextured mesh. Painted textures and baked maps require a UV remapping review.".into());
            }
        }
        let (result, selection) = match &edit.operation {
            ComponentOperation::MoveVertices { ids, offset } => (
                operations::move_vertices(mesh, &before, ids, *offset)?,
                ComponentSelection::Vertices { ids: ids.clone() },
            ),
            ComponentOperation::ExtrudeFace { face, distance } => (
                operations::extrude_face(mesh, &before, *face, *distance)?,
                ComponentSelection::Faces { ids: vec![*face] },
            ),
            ComponentOperation::BevelEdge { edge, width } => (
                operations::bevel_edge(mesh, &before, *edge, *width)?,
                ComponentSelection::Edges { ids: vec![*edge] },
            ),
        };
        let after = Topology::new(&result.mesh);
        let before_counts = before.counts();
        let after_counts = after.counts();
        if (topology_change
            && (after_counts.nonmanifold_edges != 0
                || (before_counts.watertight && !after_counts.watertight)))
            || (!topology_change
                && (before_counts.vertices != after_counts.vertices
                    || before_counts.nonmanifold_edges != after_counts.nonmanifold_edges
                    || before_counts.boundary_edges != after_counts.boundary_edges))
        {
            return Err("The component edit would merge distinct vertices or leave invalid mesh connectivity".into());
        }

        let after_ids: HashMap<_, _> = after
            .vertices
            .iter()
            .enumerate()
            .map(|(id, &point)| (point_key(point), id as VertexId))
            .collect();
        let before_positions: BTreeSet<_> =
            before.vertices.iter().copied().map(point_key).collect();
        let mut created_vertices = Vec::new();
        for point in result.created {
            let key = point_key(point);
            if before_positions.contains(&key) {
                return Err("A generated vertex would coincide with existing geometry".into());
            }
            created_vertices.push(after_ids[&key]);
        }
        let unique_created: BTreeSet<_> = created_vertices.iter().copied().collect();
        if unique_created.len() != created_vertices.len() {
            return Err("Generated vertices would collapse together".into());
        }
        let moved_vertices = result
            .moved
            .iter()
            .map(|&(before, point)| MovedVertex {
                before,
                after: after_ids[&point_key(point)],
            })
            .collect::<Vec<_>>();
        let original_moved: BTreeSet<_> =
            moved_vertices.iter().map(|vertex| vertex.before).collect();
        let removed_vertices = before
            .vertices
            .iter()
            .enumerate()
            .filter_map(|(id, &point)| {
                let id = id as VertexId;
                (!original_moved.contains(&id) && !after_ids.contains_key(&point_key(point)))
                    .then_some(id)
            })
            .collect();
        let affected_vertices: BTreeSet<_> = unique_created
            .into_iter()
            .chain(moved_vertices.iter().map(|v| v.after))
            .collect();
        let affected_faces = after
            .triangles
            .iter()
            .zip(&after.face_of_triangle)
            .filter(|(triangle, _)| triangle.iter().any(|id| affected_vertices.contains(id)))
            .map(|(_, id)| *id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let materials = material_report(mesh, &result.mesh);
        let bounds = super::Bounds::of(result.mesh.positions.iter().copied())?;
        let report = ComponentReport {
            target: edit.target.clone(),
            selection: before.select(mesh, &selection)?,
            before: before_counts,
            after: after_counts,
            moved_vertices,
            created_vertices,
            removed_vertices,
            affected_faces,
            materials,
            object_bounds: bounds.into(),
        };
        Ok(ComponentPlan {
            mesh: result.mesh,
            report,
        })
    }

    pub(crate) fn apply_sculpt_components(
        &mut self,
        plan: ComponentPlan,
    ) -> Result<String, String> {
        self.replace_sculpt_object_mesh(
            &plan.report.target.object,
            &plan.report.target.base_asset,
            plan.mesh,
        )
    }

    /// Renders a prepared edit using the regular Sculpt renderer without changing this snapshot.
    pub fn preview_sculpt_components(
        &self,
        plan: ComponentPlan,
        options: &crate::SculptRenderOptions,
    ) -> Result<(String, Vec<u8>), String> {
        let mut candidate = self.clone();
        let asset = candidate.apply_sculpt_components(plan)?;
        Ok((asset, candidate.render_mesh_png(options)?))
    }

    fn component_mesh(&self, target: &ComponentTarget) -> Result<&Mesh, String> {
        let sculpt = self.sculpt_object_state(&target.object)?;
        if sculpt.asset != target.base_asset {
            return Err("The selected Sculpt object geometry changed. Read its current component IDs and try again.".into());
        }
        Ok(&self.mesh_assets.get(&sculpt.asset)?.mesh)
    }
}

fn material_report(before: &Mesh, after: &Mesh) -> Vec<MaterialAssignment> {
    let mut old = vec![0; before.materials.len()];
    let mut new = vec![0; after.materials.len()];
    for &material in &before.material_indices {
        old[material as usize] += 1;
    }
    for &material in &after.material_indices {
        new[material as usize] += 1;
    }
    before
        .materials
        .iter()
        .zip(old)
        .zip(new)
        .map(
            |((material, before_triangles), after_triangles)| MaterialAssignment {
                material: material.clone(),
                before_triangles,
                after_triangles,
            },
        )
        .collect()
}

pub(super) fn point_key(point: Point) -> [u64; 3] {
    point.map(|value| clean_zero(value).to_bits())
}

#[cfg(test)]
mod tests;
