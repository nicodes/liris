use std::{cell::Cell, fs, path::PathBuf, process::Command};

use liris::{
    ProjectFile, SculptRenderOptions,
    sculpt_lighting::{SculptFrameRange, SculptPathOptions, inspect_sculpt_path_sequence},
};
use serde_json::{Value, json};

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sculpt-lighting-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn run(&self, args: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_liris"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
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

fn png_pixels(png: &[u8]) -> Vec<u8> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut output = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.next_frame(&mut output).unwrap();
    output
}

#[test]
fn named_sculpt_lighting_casts_shadows_and_path_frames_resume() {
    let work = Work::new();
    let project = "scene.json";
    work.run(&["sculpt", "new", project]);
    let shapes = json!({"operations":[
        {"action":"create_primitive","id":"ground","name":"Ground","primitive":{"kind":"plane","width":6,"depth":6}},
        {"action":"create_primitive","id":"cube","name":"Caster","primitive":{"kind":"box","width":1.5,"height":1.5,"depth":1.5},"local":[[1,0,0,0],[0,1,0,0.75],[0,0,1,0]]}
    ]});
    work.run(&[
        "sculpt",
        "edit-scene",
        project,
        &shapes.to_string(),
        "--if-revision",
        "0",
    ]);
    work.run(&[
        "sculpt",
        "add-camera",
        project,
        "Overhead",
        "--projection",
        "ortho",
        "--yaw",
        "22",
        "--pitch",
        "50",
        "--if-revision",
        "1",
    ]);
    let preview = |name, lighting: Option<&str>| {
        let mut args = vec![
            "sculpt", "render", project, name, "--camera", "Overhead", "--view", "material",
            "--width", "96", "--height", "72",
        ];
        if let Some(lighting) = lighting {
            args.extend(["--lighting", lighting]);
        }
        let report = work.run(&args);
        assert_eq!(report["projection"], "ortho");
        fs::read(work.0.join(name)).unwrap()
    };
    let original = preview("legacy.png", None);
    let mut actions = Vec::new();
    for (id, shadows) in [("hard", true), ("soft", false)] {
        actions.push(json!({"action":"create","id":id,"name":id}));
        actions.push(json!({"action":"set_lamp","setup":id,"lamp":{"id":"main","name":"Key","source":{"kind":"directional","position":[-2,4,3],"target":[0,0,0]},"color":[1,0.9,0.7],"intensity":4,"shadows":shadows}}));
    }
    let edit = json!({"operations":actions});
    work.run(&[
        "sculpt",
        "edit-lighting",
        project,
        &edit.to_string(),
        "--if-revision",
        "2",
    ]);
    assert_eq!(preview("legacy-after.png", None), original);
    let shadow = png_pixels(&preview("shadow.png", Some("hard")));
    let unshadowed = png_pixels(&preview("no-shadow.png", Some("soft")));
    let darkened = shadow
        .chunks_exact(4)
        .zip(unshadowed.chunks_exact(4))
        .filter(|(a, b)| a[3] == 255 && b[3] == 255 && a[0].saturating_add(20) < b[0])
        .count();
    assert!(darkened > 20, "only {darkened} pixels in the shadow");
    let setups = work.run(&["sculpt", "read-lighting", project]);
    assert_eq!(
        setups["setups"][0]["lamps"][0]["source"]["target"],
        json!([0.0, 0.0, 0.0])
    );
    assert_eq!(setups["setups"][1]["lamps"][0]["shadows"], false);

    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 8, 4);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[40, 60, 160].repeat(32))
            .unwrap();
    }
    fs::write(work.0.join("sky.png"), &png).unwrap();
    work.run(&[
        "sculpt",
        "set-environment",
        project,
        "hard",
        "sky.png",
        "--if-revision",
        "3",
    ]);
    let env = json!({"operations":[{"action":"set_environment","setup":"hard","ambient":[0.01,0.01,0.01],"strength":1,"yaw":40,"background":true}]});
    work.run(&[
        "sculpt",
        "edit-lighting",
        project,
        &env.to_string(),
        "--if-revision",
        "4",
    ]);
    let loaded = work.run(&["sculpt", "read-lighting", project]);
    assert_eq!(loaded["setups"][0]["environment"]["width"], 8);
    let sky = png_pixels(&preview("sky-preview.png", Some("hard")));
    assert!(sky[2] > sky[0] + 30);
    assert_eq!(sky[3], 255);

    work.run(&[
        "video",
        "set-timeline",
        project,
        "--fps",
        "30000/1001",
        "--frames",
        "3",
        "--if-revision",
        "5",
    ]);
    let snapshot = ProjectFile::new(work.0.join(project)).read().unwrap();
    let settings = SculptPathOptions {
        camera: SculptRenderOptions {
            width: 64,
            height: 48,
            camera: Some("Overhead".into()),
            lighting: Some("hard".into()),
            ..SculptRenderOptions::default()
        },
        samples: 2,
        bounces: 1,
        seed: 42,
        ..SculptPathOptions::default()
    };
    let (one, result) = snapshot
        .document
        .render_sculpt_path(&settings, |_, _| {}, || false)
        .unwrap();
    let (again, _) = snapshot
        .document
        .render_sculpt_path(&settings, |_, _| {}, || false)
        .unwrap();
    assert_eq!(one, again);
    let offline = SculptPathOptions {
        offline: true,
        ..settings.clone()
    };
    let checkpoint = work.0.join("tiles");
    let paused = Cell::new(false);
    assert!(
        snapshot
            .resume_sculpt_path_png(
                &checkpoint,
                &offline,
                |done, _| paused.set(done == 1),
                || paused.get()
            )
            .unwrap_err()
            .contains("cancelled")
    );
    let status = liris::sculpt_lighting::inspect_sculpt_path_tiles(&checkpoint)
        .unwrap()
        .unwrap();
    assert_eq!((status.completed, status.total), (1, 2));
    let (resumed, report) = snapshot
        .resume_sculpt_path_png(&checkpoint, &offline, |_, _| {}, || false)
        .unwrap();
    assert_eq!(resumed, one);
    assert_eq!(report.offline_work.unwrap().reused_tiles, 1);
    let (_, repeated) = snapshot
        .resume_sculpt_path_png(&checkpoint, &offline, |_, _| {}, || false)
        .unwrap();
    assert_eq!(repeated.offline_work.unwrap().reused_tiles, 2);
    let tile = checkpoint.join("tile-0000.rgba");
    let mut damaged = fs::read(&tile).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(tile, damaged).unwrap();
    assert!(
        snapshot
            .resume_sculpt_path_png(&checkpoint, &offline, |_, _| {}, || false)
            .unwrap_err()
            .contains("checksum")
    );
    let mut preview_720p = SculptPathOptions::default();
    preview_720p.camera.width = 1280;
    preview_720p.camera.height = 720;
    preview_720p.samples = 8;
    assert!(preview_720p.validate().is_err());
    preview_720p.offline = true;
    preview_720p.validate().unwrap();

    assert_eq!(result.settings.camera.view, "material");
    assert_eq!(result.settings.camera.camera.as_deref(), Some("Overhead"));
    assert_eq!(result.effective_camera.camera, None);
    assert_eq!(result.effective_camera.yaw, 22.0);
    assert_eq!(result.effective_camera.pitch, 50.0);
    let (explicit, _) = snapshot
        .document
        .render_sculpt_path(
            &SculptPathOptions {
                camera: result.effective_camera,
                ..settings.clone()
            },
            |_, _| {},
            || false,
        )
        .unwrap();
    assert_eq!(one, explicit);
    assert_eq!(result.color_profile, "sRGB");
    let directory = work.0.join("frames");
    let range = SculptFrameRange { start: 0, end: 3 };
    let stopped = Cell::new(false);
    assert!(
        snapshot
            .render_sculpt_path_sequence(
                &directory,
                range,
                &settings,
                |count, _| stopped.set(count == 1),
                || stopped.get()
            )
            .unwrap_err()
            .contains("cancelled")
    );
    assert_eq!(
        inspect_sculpt_path_sequence(&directory)
            .unwrap()
            .unwrap()
            .completed,
        1
    );
    let report = snapshot
        .render_sculpt_path_sequence(&directory, range, &settings, |_, _| {}, || false)
        .unwrap();
    assert_eq!(report.clock, Some([30000, 1001]));
    assert_eq!(report.completed, 3);
    assert_eq!(fs::read(directory.join("frame-000000.png")).unwrap(), one);
    assert_eq!(fs::read(directory.join("frame-000002.png")).unwrap(), one);
    fs::write(directory.join("frame-000001.png"), b"modified").unwrap();
    assert!(
        snapshot
            .render_sculpt_path_sequence(&directory, range, &settings, |_, _| {}, || false)
            .unwrap_err()
            .contains("failed checkpoint verification")
    );
    assert_eq!(
        fs::read(directory.join("frame-000001.png")).unwrap(),
        b"modified"
    );
}
