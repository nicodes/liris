use super::*;
use crate::{ProjectEdit, ProjectFile};

const PLANE: &[u8] = b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nusemtl Clay\nf 1 2 3 4\n";

fn stroke(
    id: &str,
    brush: OrganicBrush,
    point: Point,
    radius: f64,
    strength: f64,
    symmetry: [bool; 3],
) -> OrganicStroke {
    OrganicStroke {
        id: id.into(),
        profile: OrganicProfile {
            brush,
            radius,
            strength,
            symmetry,
        },
        samples: vec![OrganicSample {
            point,
            pressure_bp: 10_000,
        }],
    }
}

fn edit(document: &Document, operation: OrganicOperation) -> OrganicEdit {
    OrganicEdit {
        target: document.inspect_sculpt_strokes("object").unwrap().target,
        operation,
    }
}

#[test]
fn masks_and_symmetry_replay_and_edit_prior_strokes_without_replacing_the_base() {
    let source = Document::from_obj(PLANE).unwrap();
    let folder = std::env::temp_dir().join(format!("liris-organic-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let file = ProjectFile::new(folder.join("organic.json"));
    let active = file.create(source).unwrap();
    let base = active
        .document
        .sculpt_object_mesh("object")
        .unwrap()
        .asset
        .to_owned();
    let mask = stroke(
        "hide",
        OrganicBrush::Mask { erase: false },
        [-1.0, -1.0, 0.0],
        0.4,
        1.0,
        [false; 3],
    );
    let draw = stroke(
        "draw",
        OrganicBrush::Draw { inward: false },
        [-1.0, -1.0, 0.0],
        0.4,
        1.0,
        [true, false, false],
    );
    let save = |snapshot: &crate::Snapshot, operation| {
        file.update(
            Some(snapshot.revision),
            ProjectEdit::SculptOrganic(Box::new(edit(&snapshot.document, operation))),
        )
        .unwrap()
    };
    let painted = save(
        &active,
        OrganicOperation::Add {
            stroke: mask.clone(),
        },
    );
    let sculpted = save(&painted, OrganicOperation::Add { stroke: draw });
    let report = sculpted.document.inspect_sculpt_strokes("object").unwrap();
    assert_eq!(report.masked_vertices, 1);
    assert_eq!(report.base.asset, base);
    assert_ne!(report.evaluated.asset, base);
    let raw = sculpted.document.sculpt_object_mesh("object").unwrap();
    assert_eq!(raw.asset, base);
    let heights = |document: &Document| {
        document
            .with_sculpt_evaluation(|scene| {
                let mesh = scene.sculpt_object_mesh("object")?;
                let vertices = mesh
                    .positions
                    .iter()
                    .filter(|p| p[1] == -1.0)
                    .map(|p| (p[0], p[2]))
                    .collect::<Vec<_>>();
                Ok(vertices)
            })
            .unwrap()
    };
    let result = heights(&sculpted.document);
    assert!(result.contains(&(-1.0, 0.0)) && result.contains(&(1.0, 0.1)));
    let mut changed = mask;
    changed.profile.strength = 0.0;
    let reopened = file.read().unwrap();
    let edited = save(&reopened, OrganicOperation::Replace { stroke: changed });
    let result = heights(&edited.document);
    assert!(result.contains(&(-1.0, 0.1)) && result.contains(&(1.0, 0.1)));
    let restored = file
        .update(Some(edited.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(
        restored
            .document
            .inspect_sculpt_strokes("object")
            .unwrap()
            .evaluated
            .asset,
        report.evaluated.asset
    );
    assert!(restored.document.has_sculpt_strokes("object"));
    let reset = stroke(
        "clear-mask",
        OrganicBrush::ResetMask,
        [0.0; 3],
        1.0,
        1.0,
        [false; 3],
    );
    let reset = save(&restored, OrganicOperation::Add { stroke: reset });
    let baked = save(&reset, OrganicOperation::Bake);
    assert_ne!(
        baked.document.sculpt_object_mesh("object").unwrap().asset,
        base
    );
    assert!(!baked.document.has_sculpt_strokes("object"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn pointer_capture_yields_object_space_recipe_and_conforming_local_refinement() {
    let mut document = Document::from_obj(PLANE).unwrap();
    let base = document.inspect_sculpt_strokes("object").unwrap();
    let gesture = OrganicGesture {
        id: "gesture".into(),
        view: OrganicView::Front,
        profile: OrganicProfile {
            radius: 0.4,
            strength: 0.75,
            symmetry: [false; 3],
            brush: OrganicBrush::Grab { offset: [0.0; 3] },
        },
        samples: vec![
            PointerSample {
                position: [0.5, 0.5],
                pressure_bp: 9500,
            },
            PointerSample {
                position: [0.6, 0.5],
                pressure_bp: 9500,
            },
        ],
    };
    let captured = document
        .sculpt_stroke_from_gesture(&base.target, &gesture)
        .unwrap();
    assert_eq!(captured.samples[0].point, [0.0; 3]);
    assert_eq!(captured.samples[0].pressure_bp, 9500);
    let OrganicBrush::Grab { offset } = captured.profile.brush else {
        panic!("grab recipe")
    };
    assert!(offset[0] > 0.4 && offset[1] == 0.0 && offset[2] == 0.0);
    let refined = stroke(
        "local",
        OrganicBrush::Refine,
        [0.6, -0.6, 0.0],
        0.1,
        1.0,
        [false; 3],
    );
    let operation = edit(&document, OrganicOperation::Add { stroke: refined });
    let (preview, png) = document
        .preview_sculpt_stroke(operation.clone(), OrganicView::Front)
        .unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(preview.base.topology.triangles, 2);
    assert_eq!(preview.evaluated.topology.triangles, 6);
    assert_eq!(preview.evaluated.topology.vertices, 7);
    assert_eq!(preview.evaluated.topology.nonmanifold_edges, 0);
    assert_eq!(
        document
            .inspect_sculpt_strokes("object")
            .unwrap()
            .evaluated
            .asset,
        base.base.asset
    );
    document.edit_sculpt_strokes(operation).unwrap();
    let wrong = ComponentTarget {
        object: "object".into(),
        base_asset: "a".repeat(64),
    };
    assert!(
        document
            .sculpt_stroke_from_gesture(&wrong, &gesture)
            .unwrap_err()
            .contains("base changed")
    );
}
