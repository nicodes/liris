use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use liris::sculpt_animation::{
    SculptInterpolation, SculptPose, SculptTransformKey, sample_sculpt_pose,
};
use serde_json::{Value, json};

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sculpt-animation-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sculpt_animation_uses_fractional_clock_and_moves_rendered_geometry() {
    let work = Work::new();
    let p = "scene.json";
    work.ok(&["sculpt", "new", p]);
    let scene = json!({"operations":[
        {"action":"create_primitive","id":"runner","name":"Runner","primitive":{"kind":"box","width":1,"height":1,"depth":1},"local":[[1,0,0,-2],[0,1,0,0],[0,0,1,0]]},
        {"action":"create_primitive","id":"fixed","name":"Fixed","primitive":{"kind":"sphere","diameter":1},"local":[[1,0,0,3],[0,1,0,0],[0,0,1,0]]}
    ]});
    work.ok(&[
        "sculpt",
        "edit-scene",
        p,
        &scene.to_string(),
        "--if-revision",
        "0",
    ]);
    work.ok(&[
        "sculpt",
        "set-timeline",
        p,
        "--fps",
        "30000/1001",
        "--frames",
        "5",
        "--if-revision",
        "1",
    ]);
    work.ok(&[
        "sculpt",
        "add-camera",
        p,
        "Orbit",
        "--projection",
        "ortho",
        "--if-revision",
        "2",
    ]);
    let first = SculptPose {
        translation: [-2.0, 0.0, 0.0],
        ..SculptPose::default()
    };
    let last = SculptPose {
        translation: [1.0, 0.0, 0.0],
        rotation_xyzw: [
            0.0,
            0.0,
            -std::f64::consts::FRAC_1_SQRT_2,
            -std::f64::consts::FRAC_1_SQRT_2,
        ],
        scale: [2.0, 1.0, 1.0],
    };
    let camera = |yaw| json!({"projection":"ortho","yaw":yaw,"pitch":10,"zoom":1,"target":[0,0,0],"distance":3});
    let edit = json!({"operations":[
        {"action":"set_object_key","object":"runner","key":{"frame":0,"pose":first}},
        {"action":"set_object_key","object":"runner","key":{"frame":4,"pose":last}},
        {"action":"set_camera_key","camera":"Orbit","key":{"frame":0,"pose":camera(350)}},
        {"action":"set_camera_key","camera":"Orbit","key":{"frame":4,"pose":camera(10)}}
    ]});
    let edit = edit.to_string();
    work.ok(&["sculpt", "edit-animation", p, &edit, "--if-revision", "3"]);
    let base = fs::read(work.0.join(p)).unwrap();
    let sample = work.ok(&["sculpt", "sample-animation", p, "2", "--if-revision", "4"]);
    assert_eq!(
        sample["timestamp"],
        json!({"numerator":2002,"denominator":30000})
    );
    assert_eq!(sample["scene"]["objects"][0]["world"][0][3], -0.5);
    let basis = sample["scene"]["objects"][0]["world"][0][0]
        .as_f64()
        .unwrap();
    assert!((basis - 1.5 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    assert_eq!(sample["scene"]["objects"][1]["world"][0][3], 3.0);
    assert_eq!(sample["cameras"][0]["name"], "Orbit");
    assert_eq!(sample["cameras"][0]["pose"]["yaw"], 360.0);
    assert_eq!(fs::read(work.0.join(p)).unwrap(), base);
    for frame in ["0", "4"] {
        work.ok(&[
            "sculpt",
            "render",
            p,
            &format!("preview-{frame}.png"),
            "--frame",
            frame,
            "--width",
            "96",
            "--height",
            "72",
            "--camera",
            "Orbit",
        ]);
    }
    assert_ne!(
        fs::read(work.0.join("preview-0.png")).unwrap(),
        fs::read(work.0.join("preview-4.png")).unwrap()
    );
    let options =
        json!({"camera":{"width":80,"height":60,"camera":"Orbit"},"samples":1,"bounces":0});
    let sequence = work.ok(&[
        "sculpt",
        "path-sequence",
        p,
        "frames",
        "0",
        "5",
        &options.to_string(),
        "--if-revision",
        "4",
    ]);
    assert_eq!(sequence["completed"], 5);
    assert_eq!(sequence["render"]["effective_camera"]["frame"], 4);
    assert_eq!(sequence["render"]["effective_camera"]["yaw"], 10.0);
    assert_eq!(sequence["frame_projections"]["4"], "ortho");
    assert_eq!(sequence["frame_projections"].as_object().unwrap().len(), 5);
    assert_eq!(sequence["clock"], json!([30000, 1001]));
    assert_ne!(
        fs::read(work.0.join("frames/frame-000000.png")).unwrap(),
        fs::read(work.0.join("frames/frame-000004.png")).unwrap()
    );
    assert_eq!(fs::read(work.0.join(p)).unwrap(), base);
    for args in [
        vec!["sculpt", "edit-animation", p, &edit, "--if-revision", "3"],
        vec![
            "sculpt",
            "set-timeline",
            p,
            "--fps",
            "30000/1001",
            "--frames",
            "3",
            "--if-revision",
            "4",
        ],
        vec!["sculpt", "remove-camera", p, "Orbit", "--if-revision", "4"],
        vec!["sculpt", "sample-animation", p, "5", "--if-revision", "4"],
    ] {
        assert!(!work.run(&args).status.success());
        assert_eq!(fs::read(work.0.join(p)).unwrap(), base);
    }

    work.ok(&[
        "sculpt",
        "rename-camera",
        p,
        "Orbit",
        "Dolly",
        "--if-revision",
        "4",
    ]);
    let renamed = work.ok(&["sculpt", "read-animation", p]);
    assert!(renamed["animation"]["cameras"].get("Dolly").is_some());
    assert!(renamed["animation"]["cameras"].get("Orbit").is_none());
    work.ok(&["sculpt", "undo", p, "--if-revision", "5"]);
    let restored = work.ok(&["sculpt", "read-animation", p]);
    assert!(restored["animation"]["cameras"].get("Orbit").is_some());
}

#[test]
fn sculpt_quaternion_interpolation_accepts_antipodes_and_holds() {
    let left = SculptPose::default();
    let right = SculptPose {
        translation: [2.0, 0.0, 0.0],
        rotation_xyzw: [0.0, 0.0, 0.0, -1.0],
        ..SculptPose::default()
    };
    let samples = [
        SculptTransformKey {
            frame: 2,
            pose: left,
            interpolation: SculptInterpolation::Hold,
        },
        SculptTransformKey {
            frame: 8,
            pose: right,
            interpolation: SculptInterpolation::Linear,
        },
    ];
    let matrix = left
        .interpolate(right, 0.5)
        .unwrap()
        .local_matrix()
        .unwrap();
    assert_eq!(&matrix.0[0], &[1.0, 0.0, 0.0, 1.0]);
    assert_eq!(sample_sculpt_pose(&samples, 0).unwrap(), Some(left));
    assert_eq!(sample_sculpt_pose(&samples, 7).unwrap(), Some(left));
    assert_eq!(sample_sculpt_pose(&samples, 8).unwrap(), Some(right));
    assert!(sample_sculpt_pose(&[samples[1], samples[0]], 2).is_err());
}

#[test]
fn sculpt_rig_animation_samples_exact_frames_and_keeps_the_bound_base() {
    let work = Work::new();
    let project = "limb.json";
    fs::write(work.0.join("limb.obj"),
        "v -0.1 0 0\nv 0.1 0 0\nv 0.1 1 0\nv -0.1 1 0\nv 0.1 2 0\nv -0.1 2 0\nf 1 2 3 4\nf 4 3 5 6\n").unwrap();
    work.ok(&["sculpt", "import", project, "limb.obj"]);
    let base = work.ok(&["sculpt", "read-rig", project])["rig"]["asset"].clone();
    let rig = json!({"object":"object","expected_asset":base,"operations":[
        {"action":"set_bone","bone":{"id":"upper","name":"Upper","length":1}},
        {"action":"set_bone","bone":{"id":"lower","name":"Lower","parent":"upper","length":1,
            "rest":{"translation":[0,1,0],"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]}}},
        {"action":"bind","automatic":{"kind":"nearest"}},
    ]});
    work.ok(&[
        "sculpt",
        "edit-rig",
        project,
        "--spec",
        &rig.to_string(),
        "--if-revision",
        "0",
    ]);
    work.ok(&[
        "sculpt",
        "set-timeline",
        project,
        "--fps",
        "30000/1001",
        "--frames",
        "5",
        "--if-revision",
        "1",
    ]);
    let first = |interpolation| {
        json!({"action":"set_bone_key","object":"object","bone":"lower",
        "key":{"frame":0,"interpolation":interpolation,"pose":SculptPose::default()}})
    };
    let pose = SculptPose {
        rotation_xyzw: [
            0.0,
            0.0,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ],
        ..SculptPose::default()
    };
    let last = json!({"action":"set_bone_key","object":"object","bone":"lower","key":{"frame":4,"pose":pose}});
    work.ok(&[
        "sculpt",
        "edit-animation",
        project,
        &json!({"operations":[first("linear"),last]}).to_string(),
        "--if-revision",
        "2",
    ]);
    let sample = |frame: &str| work.ok(&["sculpt", "sample-animation", project, frame]);
    let middle = sample("2");
    assert_eq!(
        middle["timestamp"],
        json!({"numerator":2002,"denominator":30000})
    );
    let tip = &middle["rigs"]["object"]["joints"][1]["posed_tip"];
    assert!((tip[0].as_f64().unwrap() + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
    assert!((tip[1].as_f64().unwrap() - 1.0 - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
    assert_eq!(middle["rigs"]["object"]["asset"], base);
    assert_eq!(
        work.ok(&["sculpt", "read-rig", project])["rig"]["joints"][1]["posed_tip"],
        json!([0.0, 2.0, 0.0])
    );
    for (name, frame) in [("rest.png", "0"), ("bent.png", "2")] {
        let output = work.run(&[
            "sculpt",
            "render",
            project,
            name,
            "--width",
            "80",
            "--height",
            "80",
            "--frame",
            frame,
            "--if-revision",
            "3",
        ]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_ne!(
        fs::read(work.0.join("rest.png")).unwrap(),
        fs::read(work.0.join("bent.png")).unwrap()
    );

    let original = fs::read(work.0.join(project)).unwrap();
    for operations in [
        json!([{"action":"unbind"},{"action":"remove_bone","bone":"lower"}]),
        json!([{"action":"unbind"},{"action":"set_bone","bone":{"id":"upper","name":"Upper","parent":"lower","length":1}}]),
    ] {
        let orphan =
            json!({"object":"object","expected_asset":base,"operations":operations}).to_string();
        assert!(
            !work
                .run(&[
                    "sculpt",
                    "edit-rig",
                    project,
                    "--spec",
                    &orphan,
                    "--if-revision",
                    "3"
                ])
                .status
                .success()
        );
        assert_eq!(fs::read(work.0.join(project)).unwrap(), original);
    }
    let invalid = json!({"operations":[{"action":"set_bone_key","object":"object","bone":"missing","key":{"frame":2,"pose":pose}}]});
    assert!(
        !work
            .run(&[
                "sculpt",
                "edit-animation",
                project,
                &invalid.to_string(),
                "--if-revision",
                "3"
            ])
            .status
            .success()
    );
    assert_eq!(fs::read(work.0.join(project)).unwrap(), original);

    let hold = json!({"operations":[first("hold")]});
    work.ok(&[
        "sculpt",
        "edit-animation",
        project,
        &hold.to_string(),
        "--if-revision",
        "3",
    ]);
    assert_eq!(
        sample("2")["rigs"]["object"]["joints"][1]["posed_tip"],
        json!([0.0, 2.0, 0.0])
    );
    work.ok(&["sculpt", "undo", project]);
    assert_eq!(
        sample("2")["rigs"]["object"]["joints"][1]["posed_tip"],
        tip.clone()
    );
    let clear =
        json!({"operations":[{"action":"clear_bone_track","object":"object","bone":"lower"}]});
    work.ok(&[
        "sculpt",
        "edit-animation",
        project,
        &clear.to_string(),
        "--if-revision",
        "5",
    ]);
    assert!(work.ok(&["sculpt", "read-animation", project])["animation"].is_null());
}
