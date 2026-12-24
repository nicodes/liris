//! Exports a small neutral character and opens it again.
use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::character_tests::{assert_near, bind, bounds, leg_with, pose};
use crate::{Document, SculptExportKind};

fn leg() -> Document {
    Document::from_glb(&leg_with(|_| {})).unwrap()
}

fn root(glb: &[u8]) -> Value {
    let length = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + length]).unwrap()
}

fn scene(document: &Document) -> Vec<u8> {
    document.export_scene_glb(None).unwrap().bytes
}

fn change(document: &mut Document, operations: Value) {
    document
        .edit(&[json!({"op":"sculpt_scene","edit":{"operations":operations}})])
        .unwrap();
}

fn show(document: &mut Document, clip: &str, seconds: f64) {
    let shown = json!([{"action":"set_clip","clip":clip,"seconds":seconds}]);
    pose(document, shown).unwrap();
}

/// The same objects are at the same places, at rest and in the middle of a clip.
fn assert_same_motion(one: &Document, other: &Document, objects: &[&str]) {
    let (mut one, mut other) = (one.clone(), other.clone());
    for seconds in [0.0, 0.37, 1.0] {
        show(&mut one, "Kick", seconds);
        show(&mut other, "Kick", seconds);
        for object in objects {
            assert_near(bounds(&other, object), bounds(&one, object));
        }
    }
}

fn left_out(document: &Document) -> Vec<String> {
    document
        .sculpt_left_out(SculptExportKind::SceneGlb)
        .unwrap()
        .1
}

#[test]
fn an_exported_character_keeps_its_bones_weights_clips_and_names() {
    let mut document = leg();
    let before = scene(&document);
    let again = Document::from_glb(&before).unwrap();
    assert_same_motion(&document, &again, &["leg", "knife"]);
    assert_eq!(left_out(&document), [""; 0]);

    let file = root(&before);
    let names = |list: &str| -> Vec<Value> {
        let list = file[list].as_array().unwrap();
        list.iter().map(|entry| entry["name"].clone()).collect()
    };
    assert_eq!(names("skins"), ["Leg"]);
    assert_eq!(names("materials"), ["Cloth", "Boot"]);
    assert_eq!(
        names("nodes"),
        ["Rig", "Hip", "Knee.L", "Holster", "Leg", "Knife"]
    );
    // The bones have the clip and the knife, and the joints are the ones of the source.
    assert_eq!(file["nodes"][3]["children"], json!([5]));
    assert_eq!(file["skins"][0]["joints"], json!([1, 2]));
    assert_eq!(
        file["animations"][0]["channels"][0]["target"],
        json!({"node":2,"path":"rotation"})
    );

    let (old, new) = (
        document.sculpt_rig("leg").unwrap(),
        again.sculpt_rig("leg").unwrap(),
    );
    assert_eq!(
        serde_json::to_value(old.bones()).unwrap(),
        serde_json::to_value(new.bones()).unwrap()
    );
    // The clip has a digest of its numbers, so these are its own keys.
    assert_eq!(old.clips(), new.clips());
    assert_eq!(
        old.assets().collect::<BTreeSet<_>>(),
        new.assets().collect::<BTreeSet<_>>()
    );
    assert_eq!(scene(&again), before);

    // The moment that the project shows does not change the file.
    show(&mut document, "Kick", 1.0);
    assert_eq!(scene(&document), before);
    // One frame is a still picture of the pose.
    document
        .edit(&[json!({"op":"set_timeline","fps":24,"frames":2})])
        .unwrap();
    let still = document.export_scene_glb(Some(1)).unwrap().bytes;
    assert_eq!(root(&still).get("skins"), None);
    let still = Document::from_glb(&still).unwrap();
    assert_near(bounds(&still, "leg"), bounds(&document, "leg"));
}

#[test]
fn a_single_exported_character_has_its_name_and_its_place() {
    let mut document = leg();
    document
        .edit(&[json!({"op":"set_mesh","x":3,"scale":2,"rotate_z":90})])
        .unwrap();
    let glb = document.export_glb().unwrap();
    let file = root(&glb);
    let nodes = file["nodes"].as_array().unwrap();
    let skinned = nodes.iter().find(|node| node.get("skin").is_some());
    assert_eq!(skinned.unwrap()["name"], "Leg");
    assert_eq!(nodes.iter().filter(|n| n["name"] == "Knife").count(), 0);
    let again = Document::from_glb(&glb).unwrap();
    assert_same_motion(&document, &again, &["leg"]);
}

#[test]
fn a_moved_character_keeps_its_place_and_what_it_carries() {
    let mut document = leg();
    change(
        &mut document,
        json!([
            {"action":"create_primitive","id":"base","name":"Base",
                "primitive":{"kind":"box","width":1,"height":1,"depth":1},
                "local":[[0,-1,0,4],[1,0,0,0],[0,0,1,0]]},
            {"action":"create_primitive","id":"tag","name":"Tag",
                "primitive":{"kind":"box","width":1,"height":1,"depth":1}},
            {"action":"transform","id":"leg","local":[[2,0,0,1],[0,2,0,0],[0,0,2,5]]},
            {"action":"reparent","id":"leg","parent":"base"},
            {"action":"reparent","id":"tag","parent":"leg"},
        ]),
    );
    let again = Document::from_glb(&scene(&document)).unwrap();
    assert_same_motion(&document, &again, &["leg", "knife", "base", "tag"]);
    let objects = again.inspect_sculpt_scene().unwrap().objects;
    let parent = |id| objects.iter().find(|o| o.id == id).unwrap().parent;
    assert_eq!((parent("tag"), parent("knife")), (Some("leg"), Some("leg")));
    assert_eq!(left_out(&document), [""; 0]);
}

#[test]
fn two_bind_poses_of_a_bone_get_a_skin_each() {
    // The shin has its own skin. Its mesh is half as large, and its joints make up for it.
    let glb = leg_with(|file| {
        let binds = bind(file, 0.5);
        file.root["skins"]
            .as_array_mut()
            .unwrap()
            .push(json!({"joints":[1,2],"inverseBindMatrices":binds}));
        file.root["nodes"][4]["skin"] = json!(1);
    });
    let document = Document::from_glb(&glb).unwrap();
    let exported = scene(&document);
    let file = root(&exported);
    assert_eq!(file["skins"].as_array().unwrap().len(), 2);
    assert_eq!(file["materials"].as_array().unwrap().len(), 2);
    let again = Document::from_glb(&exported).unwrap();
    let objects = again.inspect_sculpt_scene().unwrap().objects;
    assert_eq!(objects.len(), 2);
    let leg = objects.iter().find(|o| !o.rig_bones.is_empty()).unwrap().id;
    let mut again = again.clone();
    if leg != "leg" {
        change(
            &mut again,
            json!([{"action":"rename","id":leg,"name":"Leg"}]),
        );
    }
    assert_eq!(leg, "leg");
    assert_same_motion(&document, &again, &["leg", "knife"]);
}

#[test]
fn ik_and_a_hand_pose_become_keys_and_the_clips_keep_theirs() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let mut document = leg();
    let bend = json!({"translation":[0,0,0],"rotation_xyzw":[half,0,0,half],"scale":[1,1,1]});
    pose(
        &mut document,
        json!([{"action":"set_pose","bone":"hip","pose":bend}]),
    )
    .unwrap();
    let (characters, missing) = document
        .sculpt_left_out(SculptExportKind::SceneGlb)
        .unwrap();
    assert_eq!(missing, [""; 0]);
    assert_eq!(characters[0].pose_clip.as_deref(), Some("Pose"));
    let mut again = Document::from_glb(&scene(&document)).unwrap();
    let clips = |document: &Document| document.sculpt_rig("leg").unwrap().clips().to_vec();
    assert_eq!(clips(&again)[..1], clips(&document)[..]);
    assert_eq!(clips(&again)[1].name, "Pose");
    show(&mut again, "Pose", 0.0);
    for object in ["leg", "knife"] {
        assert_near(bounds(&again, object), bounds(&document, object));
    }
    // The name of the new clip gives way to a clip of the model.
    pose(
        &mut again,
        json!([{"action":"set_pose","bone":"hip","pose":bend}]),
    )
    .unwrap();
    let (characters, _) = again.sculpt_left_out(SculptExportKind::Glb).unwrap();
    assert_eq!(characters[0].pose_clip.as_deref(), Some("Pose 2"));

    let chain = json!({"id":"reach","upper":"hip","lower":"knee-l","target":[1,1,0],
        "pole":[0,0,1],"enabled":true,"flexion_degrees":null});
    pose(
        &mut document,
        json!([{"action":"clear_pose"},{"action":"set_ik","constraint":chain}]),
    )
    .unwrap();
    assert_eq!(
        left_out(&document),
        ["1 IK control (the clips have its effect as keys)"]
    );
    let glb = scene(&document);
    let again = Document::from_glb(&glb).unwrap();
    assert_same_motion(&document, &again, &["leg", "knife"]);
    // Without a timeline, the hip gets 30 keys in each second.
    let file = root(&glb);
    let kick = &file["animations"][0];
    let input =
        &kick["samplers"][kick["channels"][0]["sampler"].as_u64().unwrap() as usize]["input"];
    let times = &file["accessors"][input.as_u64().unwrap() as usize];
    assert_eq!(
        (&times["count"], &times["max"]),
        (&json!(31), &json!([1.0]))
    );
}

#[test]
fn set_weights_go_into_the_file() {
    let mut document = leg();
    // The end of the shin follows the hip, so the knee does not move it.
    let rows: Vec<_> = (0..8)
        .map(|vertex| json!({"vertex":vertex,"influences":[{"bone":"hip","weight":1}]}))
        .collect();
    let count = document
        .inspect_sculpt_rig("leg", &[])
        .unwrap()
        .vertex_count;
    pose(
        &mut document,
        json!([{"action":"set_weights","rows":rows[..count]}]),
    )
    .unwrap();
    let again = Document::from_glb(&scene(&document)).unwrap();
    assert_same_motion(&document, &again, &["leg"]);
    let mut moved = again.clone();
    show(&mut moved, "Kick", 1.0);
    assert_near(bounds(&moved, "leg"), bounds(&again, "leg"));
}

#[test]
fn a_skeleton_that_cannot_be_in_the_file_stays_out_with_a_reason() {
    let posed = |change: &dyn Fn(&mut Document)| {
        let mut document = leg();
        show(&mut document, "Kick", 1.0);
        change(&mut document);
        let glb = scene(&document);
        assert_eq!(root(&glb).get("skins"), None);
        let again = Document::from_glb(&glb).unwrap();
        assert_near(bounds(&again, "leg"), bounds(&document, "leg"));
        assert_near(bounds(&again, "knife"), bounds(&document, "knife"));
        left_out(&document)
    };
    let because = |reason: &str| {
        [
            format!(r#"4 bones of "leg" with their weights, because {reason}"#),
            "1 clip".into(),
        ]
    };
    let found = posed(&|document| {
        let base = document.sculpt_base_asset("leg").unwrap().to_owned();
        let edit = json!({"target":{"object":"leg","base_asset":base},"operation":{"action":"add",
            "modifier":{"id":"round","enabled":true,
                "effect":{"kind":"subdivision","levels":1,"smooth":false}}}});
        document
            .edit(&[json!({"op":"sculpt_modifiers","edit":edit})])
            .unwrap();
    });
    assert_eq!(found, because(r#"the modifier "round" changes the mesh"#));
    let found = posed(&|document| {
        let local = json!([[-1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]);
        change(
            document,
            json!([{"action":"transform","id":"leg","local":local}]),
        );
    });
    assert_eq!(found, because(r#"the transform of "leg" mirrors it"#));
    let found = posed(&|document| {
        let local = json!([[1, 0.5, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]);
        change(
            document,
            json!([{"action":"transform","id":"leg","local":local}]),
        );
    });
    assert_eq!(
        found,
        because("an object of the scene has a skewed transform")
    );
}

#[test]
fn a_loose_skeleton_does_not_stop_the_one_beside_it() {
    let mut document = leg();
    document
        .edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
            {"action":"create_primitive","id":"pole","name":"Pole",
                "primitive":{"kind":"box","width":1,"height":1,"depth":1}}]}})])
        .unwrap();
    let rest = json!({"translation":[0,0,0],"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]});
    let asset = document.sculpt_base_asset("pole").unwrap().to_owned();
    document
        .edit(&[
            json!({"op":"sculpt_rig","edit":{"object":"pole","expected_asset":asset,
            "operations":[{"action":"set_bone",
                "bone":{"id":"stick","name":"Stick","parent":null,"rest":rest,"length":1}}]}}),
        ])
        .unwrap();
    let (characters, missing) = document
        .sculpt_left_out(SculptExportKind::SceneGlb)
        .unwrap();
    assert_eq!(characters.len(), 1);
    assert_eq!(characters[0].object, "leg");
    assert_eq!(
        missing,
        [r#"1 bone of "pole" with its weights, because the mesh is not bound to them"#]
    );
    let again = Document::from_glb(&scene(&document)).unwrap();
    assert_same_motion(&document, &again, &["leg", "knife", "pole"]);
}
