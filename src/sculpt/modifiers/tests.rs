use super::*;
use crate::{ProjectEdit, ProjectFile};
use serde_json::json;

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

fn edit(target: &ComponentTarget, operation: ModifierOperation) -> ModifierEdit {
    ModifierEdit {
        target: target.clone(),
        operation,
    }
}
fn add(id: &str, effect: ModifierEffect) -> ModifierOperation {
    ModifierOperation::Add {
        modifier: Modifier {
            id: id.into(),
            enabled: true,
            effect,
        },
    }
}

#[test]
fn modifier_stack_is_revisable_guarded_and_persisted_as_base_plus_operations() {
    let source = Document::from_obj(BOX).unwrap();
    let page = source.sculpt_modifier_edges("object", 0, 0, 32).unwrap();
    let edge = page
        .items
        .iter()
        .find_map(|item| match item {
            crate::sculpt_components::ComponentDetails::Edge { id, endpoints, .. }
                if endpoints
                    .iter()
                    .all(|point| point[1] == 0.0 && point[2] == 2.0) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap();
    let root = std::env::temp_dir().join(format!("liris-modifiers-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let file = ProjectFile::new(root.join("stack.json"));
    let clean = file.create(source).unwrap();
    let target = page.target;
    let bevel = add(
        "edges",
        ModifierEffect::Bevel {
            edge,
            edge_asset: target.base_asset.clone(),
            width: 0.25,
        },
    );
    let subdiv = add(
        "refine",
        ModifierEffect::Subdivision {
            levels: 1,
            smooth: true,
        },
    );
    let update = |revision, operation| {
        file.update(
            Some(revision),
            ProjectEdit::SculptModifiers(Box::new(edit(&target, operation))),
        )
    };
    let bevelled = update(clean.revision, bevel).unwrap();
    let stacked = update(bevelled.revision, subdiv).unwrap();
    let report = stacked.document.inspect_sculpt_modifiers("object").unwrap();
    assert_eq!(report.base.topology.triangles, 12);
    assert_eq!(report.evaluated.as_ref().unwrap().topology.triangles, 64);
    assert_eq!(
        stacked.document.sculpt_object_mesh("object").unwrap().asset,
        target.base_asset
    );
    assert_eq!(
        stacked.document.mesh_json().unwrap()["triangles"]
            .as_array()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        stacked
            .document
            .export_obj()
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("f "))
            .count(),
        64
    );
    let imported = Document::from_glb(&stacked.document.export_glb().unwrap()).unwrap();
    assert_eq!(
        imported
            .sculpt_object_mesh("object")
            .unwrap()
            .triangles
            .len(),
        64
    );
    assert!(stacked.document.export_usdz().unwrap().starts_with(b"PK"));
    let reopened = file.read().unwrap();
    assert_eq!(
        reopened
            .document
            .inspect_sculpt_modifiers("object")
            .unwrap()
            .evaluated
            .unwrap()
            .asset,
        report.evaluated.as_ref().unwrap().asset
    );
    assert!(
        update(
            stacked.revision,
            ModifierOperation::Move {
                id: "refine".into(),
                index: 0
            }
        )
        .is_err()
    );
    assert_eq!(file.read().unwrap().revision, stacked.revision);
    let disabled = update(
        stacked.revision,
        ModifierOperation::Enable {
            id: "refine".into(),
            enabled: false,
        },
    )
    .unwrap();
    assert_eq!(
        disabled.document.mesh_json().unwrap()["triangles"]
            .as_array()
            .unwrap()
            .len(),
        16
    );
    let applied = update(
        disabled.revision,
        ModifierOperation::ApplyFirst { id: "edges".into() },
    )
    .unwrap();
    assert_eq!(
        applied
            .document
            .sculpt_object_mesh("object")
            .unwrap()
            .triangles
            .len(),
        16
    );
    assert_eq!(
        applied
            .document
            .sculpt_modifier_stack("object")
            .unwrap()
            .len(),
        1
    );
    let undone = file
        .update(Some(applied.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(
        undone.document.sculpt_object_mesh("object").unwrap().asset,
        target.base_asset
    );
    assert_eq!(
        undone
            .document
            .sculpt_modifier_stack("object")
            .unwrap()
            .len(),
        2
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn booleans_preserve_closed_shells_and_reject_cycles_without_touching_operand() {
    let mut source = Document::from_obj(BOX).unwrap();
    source
        .edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
            {"action":"duplicate","source":"object","id":"cutter","name":"Cutter"},
            {"action":"transform","id":"cutter","local":[[1,0,0,1],[0,1,0,0.5],[0,0,1,0.25]]}
        ]}})])
        .unwrap();
    let base = source.inspect_sculpt_modifiers("object").unwrap().target;
    let cutter = source.inspect_sculpt_modifiers("cutter").unwrap().target;
    for (mode, volume) in [
        (BooleanMode::Union, 13.375),
        (BooleanMode::Difference, 5.375),
        (BooleanMode::Intersection, 2.625),
    ] {
        let mut document = source.clone();
        let operation = add(
            "shape",
            ModifierEffect::Boolean {
                operand: "cutter".into(),
                mode,
                material: "Cool".into(),
                hide_operand: true,
            },
        );
        document
            .edit_sculpt_modifiers(edit(&base, operation))
            .unwrap();
        let report = document.inspect_sculpt_modifiers("object").unwrap();
        assert!(report.evaluated.unwrap().topology.watertight);
        let resolved = document
            .with_sculpt_evaluation(|scene| {
                assert_eq!(scene.evaluated_sculpt_scene()?.len(), 1);
                let mesh = scene.sculpt_object_mesh("object")?;
                Ok(mesh
                    .triangles
                    .iter()
                    .map(|triangle| {
                        let [a, b, c] = triangle.map(|id| mesh.positions[id as usize]);
                        crate::sculpt::dot(a, crate::sculpt::cross(b, c)) / 6.0
                    })
                    .sum::<f64>())
            })
            .unwrap();
        assert!((resolved - volume).abs() < 1e-6);
        assert_eq!(
            document.sculpt_object_mesh("cutter").unwrap().asset,
            cutter.base_asset
        );
        let recursive = add(
            "bad",
            ModifierEffect::Boolean {
                operand: "object".into(),
                mode,
                material: "Cool".into(),
                hide_operand: true,
            },
        );
        assert!(
            document
                .edit_sculpt_modifiers(edit(&cutter, recursive))
                .unwrap_err()
                .contains("cycle")
        );
        assert!(source.sculpt_modifier_stack("object").unwrap().is_empty());
    }
}
