//! Opens a small neutral character: a leg of two bones that carries a box.
use serde_json::{Value, json};

use super::{ClipPlacement, open_tests::encode};
use crate::{Document, ProjectEdit, ProjectFile, SculptRenderOptions};

#[derive(Default)]
struct File {
    root: Value,
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl File {
    fn add(&mut self, kind: &str, component: u32, width: usize, size: usize, data: &[u8]) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        self.views
            .push(json!({"buffer":0,"byteOffset":self.bin.len(),"byteLength":data.len()}));
        self.bin.extend_from_slice(data);
        self.accessors.push(json!({
            "bufferView":self.views.len()-1,"componentType":component,
            "count":data.len()/width/size,"type":kind
        }));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, kind: &str, rows: &[[f32; N]]) -> usize {
        let data: Vec<_> = rows
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        self.add(kind, 5126, N, 4, &data)
    }

    fn finish(mut self) -> Vec<u8> {
        self.root["asset"] = json!({"version":"2.0"});
        self.root["accessors"] = json!(self.accessors);
        self.root["bufferViews"] = json!(self.views);
        self.root["buffers"] = json!([{"byteLength":self.bin.len()}]);
        encode(&self.root, &self.bin)
    }
}

/// A flat strip from y = `low` to y = `high`. Each row follows one bone.
fn strip(file: &mut File, low: f32, high: f32, joints: [u8; 2]) -> Value {
    let points = [
        [-0.1, low, 0.0],
        [0.1, low, 0.0],
        [0.1, high, 0.0],
        [-0.1, high, 0.0],
    ];
    let position = file.floats("VEC3", &points);
    let normal = file.floats("VEC3", &[[0.0, 0.0, 1.0]; 4]);
    let [a, b] = joints;
    let rows = [[a, 0, 0, 0], [a, 0, 0, 0], [b, 0, 0, 0], [b, 0, 0, 0]];
    let joints = file.add("VEC4", 5121, 4, 1, &rows.concat());
    let weights = file.floats("VEC4", &[[1.0, 0.0, 0.0, 0.0]; 4]);
    let order: Vec<u8> = [0_u16, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let indices = file.add("SCALAR", 5123, 1, 2, &order);
    json!({"attributes":{"POSITION":position,"NORMAL":normal,"JOINTS_0":joints,"WEIGHTS_0":weights},
        "indices":indices})
}

/// The knee turns a quarter to the left in one second.
fn kick(file: &mut File, name: &str, knee: usize, interpolation: &str) -> Value {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let times = file.floats("SCALAR", &[[0.0], [1.0]]);
    let still = [0.0; 4];
    let (from, to) = ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, half, half]);
    let values = if interpolation == "CUBICSPLINE" {
        file.floats("VEC4", &[still, from, still, still, to, still])
    } else {
        file.floats("VEC4", &[from, to])
    };
    json!({"name":name,"channels":[{"sampler":0,"target":{"node":knee,"path":"rotation"}}],
        "samplers":[{"input":times,"output":values,"interpolation":interpolation}]})
}

fn bind(file: &mut File, scale: f32) -> usize {
    let matrix = |y: f32| {
        let mut m = [0.0; 16];
        for axis in [0, 5, 10] {
            m[axis] = scale;
        }
        m[13] = -y;
        m[15] = 1.0;
        m
    };
    file.floats("MAT4", &[matrix(0.0), matrix(1.0)])
}

fn leg_with(change: impl FnOnce(&mut File)) -> Vec<u8> {
    let mut file = File::default();
    let mut thigh = strip(&mut file, 0.0, 1.0, [0, 1]);
    let mut shin = strip(&mut file, 1.0, 2.0, [1, 1]);
    let mut knife = strip(&mut file, 0.0, 0.5, [0, 0]);
    let attributes = knife["attributes"].as_object_mut().unwrap();
    attributes.remove("JOINTS_0");
    attributes.remove("WEIGHTS_0");
    thigh["material"] = json!(0);
    shin["material"] = json!(1);
    let binds = bind(&mut file, 1.0);
    let clip = kick(&mut file, "Kick", 2, "LINEAR");
    file.root = json!({
        "scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[
            {"name":"Rig","children":[1,3,4]},
            {"name":"Hip","children":[2]},
            {"name":"Knee.L","translation":[0,1,0],"children":[5]},
            {"name":"Thigh","mesh":0,"skin":0,"translation":[50,0,0]},
            {"name":"Shin","mesh":1,"skin":0},
            {"name":"Holster","translation":[0,1,0],"children":[6]},
            {"name":"Knife","mesh":2}
        ],
        "meshes":[{"primitives":[thigh]},{"primitives":[shin]},{"primitives":[knife]}],
        "materials":[{"name":"Cloth"},{"name":"Boot"}],
        "skins":[{"name":"Leg","joints":[1,2],"inverseBindMatrices":binds}],
        "animations":[clip]
    });
    change(&mut file);
    file.finish()
}

fn motion(name: &str, bone: &str, interpolation: &str) -> Vec<u8> {
    let mut file = File::default();
    let clip = kick(&mut file, name, 0, interpolation);
    file.root =
        json!({"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"name":bone}],"animations":[clip]});
    file.finish()
}

fn pose(document: &mut Document, operations: Value) -> Result<(), String> {
    let edit = json!({"object":"leg","operations":operations,
        "expected_asset":document.sculpt_base_asset("leg").unwrap()});
    document.edit(&[json!({"op":"sculpt_rig","edit":edit})])
}

fn bounds(document: &Document, id: &str) -> [[f64; 3]; 2] {
    document
        .with_sculpt_evaluation(|scene| {
            let scene = scene.inspect_sculpt_scene()?;
            let object = scene.objects.iter().find(|object| object.id == id);
            let bounds = object.unwrap().bounds;
            Ok([bounds.min, bounds.max])
        })
        .unwrap()
}

fn assert_near(found: [[f64; 3]; 2], expected: [[f64; 3]; 2]) {
    let near = found
        .iter()
        .flatten()
        .zip(expected.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(near, "{found:?} is not {expected:?}");
}

#[test]
fn sculpt_opens_a_character_with_its_weights_clips_and_carried_parts() {
    let glb = leg_with(|_| {});
    let (mut document, report) = Document::from_glb_with_report(&glb, None).unwrap();
    let report = serde_json::to_value(report).unwrap();
    assert_eq!(report["object_count"], 2);
    assert_eq!(report["objects"][0]["id"], "leg");
    // The two joints, the node above them and the empty node below the knee.
    assert_eq!(report["objects"][0]["bones"], 4);
    assert_eq!(report["objects"][0]["materials"], 2);
    assert_eq!(report["objects"][1]["parent"], "leg");
    assert_eq!(report["objects"][1]["bone"], "holster");
    assert_eq!(report["clips"][0]["name"], "Kick");
    assert_eq!(report["clips"][0]["seconds"], 1.0);
    assert_eq!(report["clips"][0]["objects"], json!(["leg"]));
    assert_eq!(report.get("skipped"), None);

    // The node of a skinned mesh does not move it.
    assert_near(
        bounds(&document, "leg"),
        [[-0.1, 0.0, 0.0], [0.1, 2.0, 0.0]],
    );
    assert_near(
        bounds(&document, "knife"),
        [[-0.1, 2.0, 0.0], [0.1, 2.5, 0.0]],
    );

    pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Kick","seconds":1.0}]),
    )
    .unwrap();
    assert_near(
        bounds(&document, "leg"),
        [[-1.0, 0.0, 0.0], [0.1, 1.1, 0.0]],
    );
    assert_near(
        bounds(&document, "knife"),
        [[-1.5, 0.9, 0.0], [-1.0, 1.1, 0.0]],
    );

    let saved = serde_json::to_vec(&document).unwrap();
    let reopened: Document = serde_json::from_slice(&saved).unwrap();
    let options = SculptRenderOptions::default();
    assert_eq!(
        reopened.render_mesh_png(&options).unwrap(),
        document.render_mesh_png(&options).unwrap()
    );

    // An export has the pose, and a pose on top of the clip adds to it.
    let again = Document::from_glb(&document.export_scene_glb(None).unwrap().bytes).unwrap();
    assert_near(bounds(&again, "leg"), bounds(&document, "leg"));
    let half = std::f64::consts::FRAC_1_SQRT_2;
    pose(
        &mut document,
        json!([{"action":"set_pose","bone":"knee-l","pose":{
        "translation":[0,0,0],"rotation_xyzw":[0,0,-half,half],"scale":[1,1,1]}}]),
    )
    .unwrap();
    assert_near(
        bounds(&document, "leg"),
        [[-0.1, 0.0, 0.0], [0.1, 2.0, 0.0]],
    );

    let error = pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Kick","seconds":1.5}]),
    );
    assert!(error.unwrap_err().contains("runs from 0 to 1 seconds"));
    let error = pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Jump","seconds":0}]),
    );
    assert!(
        error
            .unwrap_err()
            .contains(r#"no clip "Jump". It has "Kick""#)
    );
}

#[test]
fn sculpt_adds_clips_of_another_file_to_a_character() {
    let directory = std::env::temp_dir();
    let path = directory.join(format!("liris-test-clips-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = ProjectFile::new(&path);
    file.create(Document::from_glb(&leg_with(|_| {})).unwrap())
        .unwrap();

    let clips = ClipPlacement::new(&motion("Stamp", "Knee.L", "CUBICSPLINE")).unwrap();
    let mut document = file.read().unwrap().document;
    let added = document.add_sculpt_clips(None, &clips).unwrap();
    assert_eq!(added.object, "leg");
    assert_eq!((added.clips[0].bones, added.clips[0].replaced), (1, false));
    let edit = ProjectEdit::AddClips("leg".into(), Box::new(clips));
    file.update(Some(0), edit).unwrap();
    let mut document = file.read().unwrap().document;
    pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Stamp","seconds":1.0}]),
    )
    .unwrap();
    assert_near(
        bounds(&document, "leg"),
        [[-1.0, 0.0, 0.0], [0.1, 1.1, 0.0]],
    );

    // A clip with a known name replaces it, and Undo brings the old one back.
    let clips = ClipPlacement::new(&motion("Kick", "Knee.L", "STEP")).unwrap();
    assert!(document.add_sculpt_clips(None, &clips).unwrap().clips[0].replaced);
    let edit = ProjectEdit::AddClips("leg".into(), Box::new(clips));
    file.update(Some(1), edit).unwrap();
    let undone = file.update(Some(2), ProjectEdit::Undo).unwrap().document;
    assert_eq!(undone.sculpt_clips("leg").unwrap().0.len(), 2);
    std::fs::remove_file(path).unwrap();

    let clips = ClipPlacement::new(&motion("Wave", "Elbow", "LINEAR")).unwrap();
    let error = document.add_sculpt_clips(None, &clips).unwrap_err();
    assert!(error.contains(r#"The clips move "Elbow""#), "{error}");
    assert!(error.contains(r#""Knee.L""#), "{error}");
    let error = Document::from_glb(&motion("Wave", "Elbow", "LINEAR")).unwrap_err();
    assert!(error.contains("liris sculpt add-clips"), "{error}");
}

#[test]
fn sculpt_shows_a_character_whose_mesh_is_not_in_the_rest_pose() {
    // The skeleton has the scale of centimeters and the mesh that of meters.
    let glb = leg_with(|file| {
        file.root["nodes"][0]["scale"] = json!([0.5, 0.5, 0.5]);
    });
    let mut document = Document::from_glb(&glb).unwrap();
    assert_near(
        bounds(&document, "leg"),
        [[-0.05, 0.0, 0.0], [0.05, 1.0, 0.0]],
    );
    pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Kick","seconds":1.0}]),
    )
    .unwrap();
    assert_near(
        bounds(&document, "leg"),
        [[-0.5, 0.0, 0.0], [0.05, 0.55, 0.0]],
    );
}

#[test]
fn sculpt_objects_can_hang_from_a_bone_and_come_off_again() {
    let mut document = Document::from_glb(&leg_with(|_| {})).unwrap();
    pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Kick","seconds":1.0}]),
    )
    .unwrap();
    let scene = |operations: Value| json!({"op":"sculpt_scene","edit":{"operations":operations}});
    document
        .edit(&[scene(json!([
            {"action":"create_primitive","id":"ball","name":"Ball","primitive":{"kind":"sphere","diameter":1}},
            {"action":"reparent","id":"ball","parent":"leg","bone":"Knee.L"}
        ]))])
        .unwrap();
    let center = |document: &Document| {
        let [low, high] = bounds(document, "ball");
        std::array::from_fn::<_, 3, _>(|axis| (low[axis] + high[axis]) / 2.0)
    };
    let near = |found: [f64; 3], expected: [f64; 3]| {
        assert!(
            found
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-3),
            "{found:?} is not {expected:?}"
        );
    };
    near(center(&document), [0.0, 1.0, 0.0]);
    let up = json!([[1, 0, 0, 0], [0, 1, 0, 1], [0, 0, 1, 0]]);
    document
        .edit(&[scene(
            json!([{"action":"transform","id":"ball","local":up}]),
        )])
        .unwrap();
    near(center(&document), [-1.0, 1.0, 0.0]);
    document
        .edit(&[scene(
            json!([{"action":"reparent","id":"ball","parent":null,"keep_world":true}]),
        )])
        .unwrap();
    pose(&mut document, json!([{"action":"clear_clip"}])).unwrap();
    near(center(&document), [-1.0, 1.0, 0.0]);

    let error = document
        .edit(&[scene(
            json!([{"action":"reparent","id":"ball","parent":"leg","bone":"Toe"}]),
        )])
        .unwrap_err();
    assert!(
        error.contains(r#"no bone "Toe". It has "Rig", "Hip""#),
        "{error}"
    );
    let error = pose(&mut document, json!([{"action":"detach"}])).unwrap_err();
    assert!(
        error.contains("has no skeleton, but the object hangs"),
        "{error}"
    );
}

/// Two equal triangles, one on each bone. The clip `Close` lays one on the other.
fn shutter() -> Vec<u8> {
    let mut file = File::default();
    let half = |low: f32| [[0.0, low, 0.0], [0.5, low, 0.0], [0.0, low + 0.5, 0.0]];
    let position = file.floats("VEC3", &[half(0.0), half(1.0)].concat());
    let normal = file.floats("VEC3", &[[0.0, 0.0, 1.0]; 6]);
    let uv = file.floats("VEC2", &[[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]].repeat(2));
    let joints = [[0_u8, 0, 0, 0]; 3]
        .into_iter()
        .chain([[1, 0, 0, 0]; 3])
        .flatten()
        .collect::<Vec<_>>();
    let joints = file.add("VEC4", 5121, 4, 1, &joints);
    let weights = file.floats("VEC4", &[[1.0, 0.0, 0.0, 0.0]; 6]);
    let binds = bind(&mut file, 1.0);
    let times = file.floats("SCALAR", &[[0.0], [1.0]]);
    let slide = file.floats("VEC3", &[[0.0, 1.0, 0.0], [0.0, 0.0, 0.0]]);
    file.root = json!({
        "scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[
            {"name":"Rig","children":[1,3]},
            {"name":"Frame","children":[2]},
            {"name":"Slide","translation":[0,1,0]},
            {"name":"Shutter","mesh":0,"skin":0}
        ],
        "meshes":[{"primitives":[{"attributes":{"POSITION":position,"NORMAL":normal,
            "TEXCOORD_0":uv,"JOINTS_0":joints,"WEIGHTS_0":weights}}]}],
        "skins":[{"joints":[1,2],"inverseBindMatrices":binds}],
        "animations":[{"name":"Close",
            "channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}],
            "samplers":[{"input":times,"output":slide}]}]
    });
    file.finish()
}

#[test]
fn sculpt_shows_a_pose_that_makes_vertices_equal() {
    let (mut document, _) = Document::from_glb_with_report(&shutter(), Some("leg")).unwrap();
    let options = SculptRenderOptions::default();
    let vertices = |document: &Document| {
        document
            .with_sculpt_evaluation(|scene| Ok(scene.sculpt_object_mesh("leg")?.positions.len()))
            .unwrap()
    };
    assert_eq!(vertices(&document), 6);
    pose(
        &mut document,
        json!([{"action":"set_clip","clip":"Close","seconds":1.0}]),
    )
    .unwrap();
    assert_eq!(vertices(&document), 3);
    assert_near(bounds(&document, "leg"), [[0.0, 0.0, 0.0], [0.5, 0.5, 0.0]]);
    document.render_mesh_png(&options).unwrap();
    // The project keeps the mesh at rest, so another moment shows all of it again.
    let saved = serde_json::to_vec(&document).unwrap();
    let mut reopened: Document = serde_json::from_slice(&saved).unwrap();
    pose(&mut reopened, json!([{"action":"clear_clip"}])).unwrap();
    assert_eq!(vertices(&reopened), 6);
}

#[test]
fn sculpt_names_a_model_after_its_file() {
    let ids = |document: &Document| -> Vec<String> {
        let scene = document.inspect_sculpt_scene().unwrap();
        let objects = scene.objects.iter();
        objects.map(|object| object.id.to_owned()).collect()
    };
    let directory = std::env::temp_dir();
    let path = directory.join(format!("liris-test-names-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = ProjectFile::new(&path);
    let glb = leg_with(|_| {});
    let (document, report) = Document::from_glb_with_report(&glb, Some("Left Leg")).unwrap();
    assert_eq!(report.model.as_deref(), Some("Left Leg"));
    assert_eq!(ids(&document), ["left-leg", "knife"]);
    file.create(document).unwrap();
    // The same skeleton from another file, and then the same file again.
    for (revision, name) in ["right-leg", "right-leg"].into_iter().enumerate() {
        let edit = ProjectEdit::place_glb(&glb, Some(name)).unwrap();
        file.update(Some(revision as u64), edit).unwrap();
    }
    let document = file.read().unwrap().document;
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        ids(&document),
        [
            "left-leg",
            "knife",
            "right-leg",
            "knife-2",
            "right-leg-2",
            "knife-3"
        ]
    );
    // A thing with a skeleton that somebody holds is not the one to pose.
    let mut held = document.clone();
    assert!(held.sculpt_rigged_object(None).is_err());
    let beside =
        held.sculpt_rigged_object_beside(None, &["right-leg".into(), "right-leg-2".into()]);
    assert_eq!(beside.unwrap(), "left-leg");
    held.edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
        {"action":"reparent","id":"right-leg","parent":"left-leg","bone":"Hip"},
        {"action":"reparent","id":"right-leg-2","parent":"left-leg","bone":"Knee.L"}
    ]}})])
    .unwrap();
    assert_eq!(held.sculpt_rigged_object(None).unwrap(), "left-leg");
    assert_eq!(
        held.sculpt_rigged_object(Some("right-leg")).unwrap(),
        "right-leg"
    );

    // The knife hangs from the leg, so the leg alone moves the whole model.
    let parts = |name| document.sculpt_model_parts(name);
    assert_eq!(parts("Left Leg").unwrap(), ["left-leg"]);
    assert_eq!(parts("right-leg-2").unwrap(), ["right-leg-2"]);
    assert_eq!(parts("knife").unwrap(), ["knife"]);
    let error = parts("boot").unwrap_err();
    assert!(
        error.contains(r#"no object "boot". It has "left-leg""#),
        "{error}"
    );
    assert!(error.contains(r#"the models "Left Leg""#), "{error}");
}

#[test]
fn sculpt_names_the_broken_part_of_a_skeleton() {
    let error = |change: fn(&mut File)| Document::from_glb(&leg_with(change)).unwrap_err();
    for (expected, message) in [
        (
            r#"skins[0] "Leg": the joint nodes[9] is not in the scene"#,
            error(|file| file.root["skins"][0]["joints"] = json!([1, 9])),
        ),
        (
            "joint 1 does not exist, because the skin has 1 joints",
            error(|file| file.root["skins"][0]["joints"] = json!([1])),
        ),
        (
            r#"nodes[2] "Knee.L": a bone needs a positive scale"#,
            error(|file| file.root["nodes"][2]["scale"] = json!([-1, 1, 1])),
        ),
    ] {
        assert!(
            message.contains(expected),
            "{expected:?} is not in {message:?}"
        );
    }
}

#[test]
fn sculpt_plays_clips_on_the_timeline_and_renders_the_frames() {
    let mut document = Document::from_glb(&leg_with(|_| {})).unwrap();
    let play = |document: &mut Document, key: Value| {
        document.edit(&[json!({"op":"sculpt_animation","edit":{"operations":[
            {"action":"set_clip_key","object":"leg","key":key}]}})])
    };
    document
        .edit(&[json!({"op":"set_timeline","fps":8,"frames":17})])
        .unwrap();
    let still = |seconds: f64| {
        let mut document = Document::from_glb(&leg_with(|_| {})).unwrap();
        pose(
            &mut document,
            json!([{"action":"set_clip","clip":"Kick","seconds":seconds}]),
        )
        .unwrap();
        bounds(&document, "leg")
    };
    let at = |document: &Document, frame| bounds(&document.at_frame(frame).unwrap(), "leg");

    play(&mut document, json!({"frame":4,"clip":"Kick"})).unwrap();
    for (frame, seconds) in [(0, 0.0), (4, 0.0), (6, 0.25), (12, 1.0), (16, 1.0)] {
        assert_near(at(&document, frame), still(seconds));
    }
    play(
        &mut document,
        json!({"frame":4,"clip":"Kick","from":0.5,"speed":0.5,"repeat":true}),
    )
    .unwrap();
    for (frame, seconds) in [(4, 0.5), (8, 0.75), (12, 0.0), (16, 0.25)] {
        assert_near(at(&document, frame), still(seconds));
    }
    // The next clip takes over, and the project itself keeps its pose.
    play(&mut document, json!({"frame":8,"clip":"Kick"})).unwrap();
    assert_near(at(&document, 7), still(0.6875));
    assert_near(at(&document, 8), still(0.0));
    assert_near(bounds(&document, "leg"), still(0.0));

    // A blend starts in the pose of the clip before and ends in the new one.
    play(&mut document, json!({"frame":0,"clip":"Kick","from":1.0})).unwrap();
    document
        .edit(&[json!({"op":"sculpt_animation","edit":{"operations":[
            {"action":"remove_clip_key","object":"leg","frame":4}]}})])
        .unwrap();
    play(
        &mut document,
        json!({"frame":8,"clip":"Kick","speed":0.01,"blend":0.5}),
    )
    .unwrap();
    assert_near(at(&document, 7), still(1.0));
    assert_near(at(&document, 8), still(1.0));
    assert_near(at(&document, 12), still(0.005));
    let halfway = at(&document, 10);
    assert_ne!(halfway, at(&document, 8));
    assert_ne!(halfway, at(&document, 12));

    for (key, expected) in [
        (
            json!({"frame":0,"clip":"Kick","blend":-1}),
            "from 0 to 60 seconds",
        ),
        (json!({"frame":0,"clip":"Jump"}), "no clip \"Jump\""),
        (
            json!({"frame":0,"clip":"Kick","from":2}),
            "cannot start at 2",
        ),
        (
            json!({"frame":0,"clip":"Kick","speed":0}),
            "from 0.01 to 100",
        ),
    ] {
        let error = play(&mut document.clone(), key).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }

    let directory = std::env::temp_dir().join(format!("liris-test-frames-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let project = directory.with_extension("json");
    let _ = std::fs::remove_file(&project);
    let file = ProjectFile::new(&project);
    file.create(document.clone()).unwrap();
    let options = SculptRenderOptions {
        width: 32,
        height: 32,
        ..SculptRenderOptions::default()
    };
    file.read()
        .unwrap()
        .write_sculpt_frames(&directory, 9, 12, &options)
        .unwrap();
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 4);
    let frame = SculptRenderOptions {
        frame: Some(12),
        ..options
    };
    assert_eq!(
        std::fs::read(directory.join("frame_00013.png")).unwrap(),
        document.render_mesh_png(&frame).unwrap()
    );
    std::fs::remove_dir_all(directory).unwrap();

    // The movie keeps the transparent background, also as footage in a film.
    if crate::test_ffmpeg::ffmpeg().is_none() {
        std::fs::remove_file(project).unwrap();
        return;
    }
    let tools = crate::CodecTools::discover().unwrap();
    let movie = project.with_extension("mov");
    let _ = std::fs::remove_file(&movie);
    let clear = SculptRenderOptions {
        background: "transparent".into(),
        frame: None,
        ..frame
    };
    let size = file
        .read()
        .unwrap()
        .write_sculpt_movie(&movie, 9, 12, &clear);
    assert_eq!(size.unwrap(), std::fs::metadata(&movie).unwrap().len());
    let probe = tools
        .probe_recording(&std::fs::File::open(&movie).unwrap())
        .unwrap();
    assert!(probe.alpha);
    assert_eq!(
        (probe.width, probe.height, probe.duration_us),
        (32, 32, 500_000)
    );
    std::fs::remove_file(movie).unwrap();
    std::fs::remove_file(project).unwrap();
}
