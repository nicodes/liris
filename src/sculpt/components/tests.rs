use serde_json::json;

use super::*;
use crate::{ProjectEdit, ProjectError, ProjectFile};

const BOX: &[u8] = br#"v 0 0 0
v 2 0 0
v 2 2 0
v 0 2 0
v 0 0 2
v 2 0 2
v 2 2 2
v 0 2 2
usemtl Cool
f 1 4 3 2
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4 1 5 8
usemtl Warm
f 5 6 7 8
"#;

fn top_face(document: &Document) -> (ComponentTarget, FaceId) {
    let page = document
        .sculpt_components("object", ComponentKind::Faces, 0, 32)
        .unwrap();
    assert!(page.topology.watertight);
    assert_eq!(
        (
            page.topology.vertices,
            page.topology.edges,
            page.topology.faces
        ),
        (8, 12, 6)
    );
    let top = page
        .items
        .iter()
        .find_map(|item| match item {
            ComponentDetails::Face {
                id,
                normal,
                material,
                ..
            } if *normal == [0.0, 0.0, 1.0] && material == "Warm" => Some(*id),
            _ => None,
        })
        .unwrap();
    (page.target, top)
}

fn upper_edge(document: &Document, object: &str) -> (ComponentTarget, EdgeId) {
    let page = document
        .sculpt_components(object, ComponentKind::Edges, 0, 32)
        .unwrap();
    let edge = page
        .items
        .iter()
        .find_map(|item| match item {
            ComponentDetails::Edge { id, endpoints, .. }
                if endpoints
                    .iter()
                    .all(|point| point[1] == 0.0 && point[2] == 2.0) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap();
    (page.target, edge)
}

#[test]
fn extrudes_a_material_region_into_a_watertight_undoable_shell() {
    let source = Document::from_obj(BOX).unwrap();
    let (target, face) = top_face(&source);
    let edit = ComponentEdit {
        target: target.clone(),
        operation: ComponentOperation::ExtrudeFace {
            face,
            distance: 0.5,
        },
    };
    let plan = source.prepare_sculpt_components(&edit).unwrap();
    let report = plan.report();
    assert!(report.before.watertight && report.after.watertight);
    assert_eq!(
        (
            report.after.vertices,
            report.after.faces,
            report.after.triangles
        ),
        (12, 10, 20)
    );
    assert_eq!(report.object_bounds.max, [2.0, 2.0, 2.5]);
    assert_eq!(report.created_vertices.len(), 4);
    assert!(report.removed_vertices.is_empty());
    assert_eq!(report.materials[0].after_triangles, 10);
    assert_eq!(report.materials[1].after_triangles, 10);
    let (preview, png) = source
        .preview_sculpt_components(
            plan,
            &crate::SculptRenderOptions {
                width: 96,
                height: 72,
                view: "wire".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        source.sculpt_object_mesh("object").unwrap().asset,
        target.base_asset
    );
    let folder = std::env::temp_dir().join(format!("liris-component-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let file = ProjectFile::new(folder.join("mesh.json"));
    let snapshot = file.create(source).unwrap();
    let plan = snapshot.document.prepare_sculpt_components(&edit).unwrap();
    assert!(matches!(
        file.update(
            Some(snapshot.revision + 1),
            ProjectEdit::SculptComponents(Box::new(plan))
        ),
        Err(ProjectError::Conflict { .. })
    ));
    let plan = snapshot.document.prepare_sculpt_components(&edit).unwrap();
    let saved = file
        .update(
            Some(snapshot.revision),
            ProjectEdit::SculptComponents(Box::new(plan)),
        )
        .unwrap();
    let reopened = file.read().unwrap();
    assert_eq!(
        reopened
            .document
            .sculpt_object_mesh("object")
            .unwrap()
            .asset,
        preview
    );
    assert!(reopened.document.prepare_sculpt_components(&edit).is_err());
    let undone = file
        .update(Some(saved.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(
        undone.document.sculpt_object_mesh("object").unwrap().asset,
        target.base_asset
    );
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn bevel_clips_four_adjacent_faces_and_only_changes_its_object() {
    let mut document = Document::from_obj(BOX).unwrap();
    document
        .edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
            {"action":"duplicate","source":"object","id":"copy","name":"Copy"},
            {"action":"transform","id":"copy","local":[[1,0,0,6],[0,1,0,0],[0,0,1,0]]}
        ]}})])
        .unwrap();
    let (target, edge) = upper_edge(&document, "copy");
    let edit = ComponentEdit {
        target: target.clone(),
        operation: ComponentOperation::BevelEdge { edge, width: 0.25 },
    };
    let plan = document.prepare_sculpt_components(&edit).unwrap();
    let report = plan.report();
    assert_eq!(
        (
            report.after.vertices,
            report.after.faces,
            report.after.triangles
        ),
        (10, 7, 16)
    );
    assert!(report.after.watertight);
    assert_eq!(report.created_vertices.len(), 4);
    assert_eq!(report.removed_vertices.len(), 2);
    let asset = document.apply_sculpt_components(plan).unwrap();
    assert_ne!(asset, target.base_asset);
    let scene = document.inspect_sculpt_scene().unwrap();
    let original = &scene.objects[0];
    let modified = &scene.objects[1];
    assert_eq!(scene.active, Some("object"));
    assert_eq!(modified.world.position([0.0; 3]), [6.0, 0.0, 0.0]);
    assert_eq!(original.asset, target.base_asset);
    assert_eq!(modified.asset, asset);
    let mut document = Document::from_obj(BOX).unwrap();
    let (target, edge) = upper_edge(&document, "object");
    let texture = crate::png_render::encode_png(2, 2, [233, 10, 15, 255].repeat(4)).unwrap();
    let tile = document
        .sculpt_object_state("object")
        .unwrap()
        .material_tiles()
        .unwrap()[0][0];
    document
        .apply_texture(crate::TexturePlacement::new(&texture, "Cool", tile).unwrap())
        .unwrap();
    let unsupported = ComponentEdit {
        target,
        operation: ComponentOperation::BevelEdge { edge, width: 0.25 },
    };
    assert!(
        document
            .prepare_sculpt_components(&unsupported)
            .err()
            .unwrap()
            .contains("UV remapping")
    );
}

#[test]
fn moving_a_geometric_vertex_preserves_uv_coordinates_and_checks_limits() {
    let mut document = Document::from_obj(BOX).unwrap();
    let page = document
        .sculpt_components("object", ComponentKind::Vertices, 0, 32)
        .unwrap();
    let vertex = page
        .items
        .iter()
        .find_map(|item| match item {
            ComponentDetails::Vertex { id, position } if *position == [2.0, 2.0, 2.0] => Some(*id),
            _ => None,
        })
        .unwrap();
    let create = |offset| ComponentEdit {
        target: page.target.clone(),
        operation: ComponentOperation::MoveVertices {
            ids: vec![vertex],
            offset,
        },
    };
    assert!(
        document
            .prepare_sculpt_components(&create([0.0, 0.0, -2.0]))
            .is_err()
    );
    let before = document.sculpt_object_mesh("object").unwrap();
    // Compare the UV indexed by each triangle corner, independent of render-vertex interning.
    let uv_by_corner = |mesh: &crate::sculpt_scene::ObjectMesh<'_>| {
        mesh.triangles
            .iter()
            .map(|triangle| triangle.map(|index| mesh.uvs[index as usize]))
            .collect::<Vec<_>>()
    };
    let before_uv = uv_by_corner(&before);
    let plan = document
        .prepare_sculpt_components(&create([0.0, 0.0, 0.2]))
        .unwrap();
    assert_eq!(plan.report().moved_vertices.len(), 1);
    assert!(plan.report().after.watertight);
    document.apply_sculpt_components(plan).unwrap();
    assert_eq!(
        uv_by_corner(&document.sculpt_object_mesh("object").unwrap()),
        before_uv
    );
}
