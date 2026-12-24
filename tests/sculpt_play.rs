//! `sculpt play` and the length of the timeline, and the names of exported files.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use serde_json::{Value, json};

/// A triangle on one bone. The clip `Turn` takes one second, and `Rise` two.
fn character() -> Vec<u8> {
    let mut bin = Vec::new();
    let (mut views, mut accessors) = (Vec::new(), Vec::new());
    let mut add = |kind: &str, component: u32, count: usize, data: Vec<u8>| {
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":data.len()}));
        bin.extend(data);
        accessors.push(
            json!({"bufferView":views.len()-1,"componentType":component,"count":count,"type":kind}),
        );
        accessors.len() - 1
    };
    let floats = |values: &[f32]| -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    };
    let position = add(
        "VEC3",
        5126,
        3,
        floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.]),
    );
    let normal = add("VEC3", 5126, 3, floats(&[0., 0., 1.].repeat(3)));
    let joints = add("VEC4", 5121, 3, vec![0; 12]);
    let weights = add("VEC4", 5126, 3, floats(&[1., 0., 0., 0.].repeat(3)));
    let mut unit = [0.; 16];
    for index in [0, 5, 10, 15] {
        unit[index] = 1.;
    }
    let bind = add("MAT4", 5126, 1, floats(&unit));
    let mut clip = |name: &str, seconds: f32| {
        let times = add("SCALAR", 5126, 2, floats(&[0., seconds]));
        let places = add("VEC3", 5126, 2, floats(&[0., 0., 0., 0., 1., 0.]));
        json!({"name":name,"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}],
            "samplers":[{"input":times,"output":places,"interpolation":"LINEAR"}]})
    };
    let clips = [clip("Turn", 1.), clip("Rise", 2.)];
    let root = json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"name":"Rig","children":[1,2]},{"name":"Bone"},{"name":"Body","mesh":0,"skin":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":position,"NORMAL":normal,
            "JOINTS_0":joints,"WEIGHTS_0":weights}}]}],
        "skins":[{"joints":[1],"inverseBindMatrices":bind}],"animations":clips,
        "accessors":accessors,"bufferViews":views,"buffers":[{"byteLength":bin.len()}]
    });
    let mut text = root.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut file = b"glTF".to_vec();
    file.extend(2_u32.to_le_bytes());
    file.extend((28 + text.len() as u32 + bin.len() as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        file.extend((chunk.len() as u32).to_le_bytes());
        file.extend(kind);
        file.extend(chunk);
    }
    file
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("liris-sculpt-play-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("figure.glb"), character()).unwrap();
        let folder = Self(root);
        folder.ok("sculpt import h.json figure.glb");
        folder
    }

    fn liris(&self, line: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .args(line.split(' '))
            .output()
            .unwrap()
    }

    fn ok(&self, line: &str) -> Value {
        let output = self.liris(line);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{line}: {error}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn fails(&self, line: &str) -> String {
        let output = self.liris(line);
        assert!(!output.status.success(), "{line}");
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        error["error"].as_str().unwrap().to_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_timeline_that_play_made_grows_with_the_clips() {
    let folder = Folder::new();
    let first = folder.ok("sculpt play h.json Turn --frame 0 --repeat");
    assert_eq!(
        (&first["clip_ends_at_frame"], &first["timeline_frames"]),
        (&json!(30), &json!(31))
    );
    let second = folder.ok("sculpt play h.json Rise --frame 40 --blend 0.3");
    assert_eq!(
        (&second["clip_ends_at_frame"], &second["timeline_frames"]),
        (&json!(100), &json!(101))
    );
    // A clip that ends before the last one changes nothing.
    let inside = folder.ok("sculpt play h.json Turn --frame 20");
    assert_eq!(inside["timeline_frames"], 101);
}

#[test]
fn a_chosen_length_stays_and_the_error_names_the_command() {
    let folder = Folder::new();
    folder.ok("sculpt set-timeline h.json --fps 24 --frames 20");
    let cut = folder.ok("sculpt play h.json Turn");
    assert_eq!(cut["timeline_frames"], 20);
    let error = folder.fails("sculpt play h.json Rise --frame 30");
    let command = "sculpt set-timeline h.json --fps 24 --frames 79";
    assert!(
        error.contains(&format!(
            "last frame of the timeline, 19. To make it longer, use liris {command}"
        )),
        "{error}"
    );
    let error = folder.fails("sculpt play h.json Jump --frame 30");
    assert!(error.contains(r#"It has "Turn", "Rise""#), "{error}");
    let error = folder.fails("sculpt render h.json a.png --frame 30");
    assert!(
        error.contains("use set-timeline --fps 24 --frames 31"),
        "{error}"
    );
    folder.ok(command);
    let long = folder.ok("sculpt play h.json Rise --frame 30");
    assert_eq!(
        (&long["clip_ends_at_frame"], &long["timeline_frames"]),
        (&json!(78), &json!(79))
    );
}

#[test]
fn an_export_names_what_it_leaves_out() {
    let folder = Folder::new();
    let bones = "2 bones with their weights";
    let left_out =
        |name: &str| folder.ok(&format!("sculpt export h.json {name}"))["left_out"].clone();
    for name in ["x.obj", "x.usdz", "x.usda"] {
        assert_eq!(left_out(name), json!([bones, "2 clips"]), "{name}");
    }
    // A GLB has the whole character.
    let whole = folder.ok("sculpt export h.json x.glb");
    assert_eq!(whole.get("left_out"), None);
    let characters = json!([{"object":"figure","bones":2,"clips":2}]);
    assert_eq!(whole["characters"], characters);
    folder.ok("sculpt import again.json x.glb");
    let clips = |name: &str| folder.ok(&format!("sculpt pose {name}"))["clips"].clone();
    assert_eq!(clips("again.json"), clips("h.json"));
    folder.ok("sculpt play h.json Turn");
    let still = "the animation of the timeline";
    assert_eq!(left_out("y.glb"), json!([still]));
    let scene = folder.ok("sculpt export-scene-glb h.json scene.glb");
    assert_eq!(scene["left_out"], json!([still]));
    assert_eq!(scene["characters"], characters);
    // One frame is a still pose.
    let scene = folder.ok("sculpt export-scene-glb h.json frame.glb --frame 3");
    assert_eq!(scene["left_out"], json!([bones, "2 clips", still]));
    assert_eq!(scene.get("characters"), None);
    // A model without such parts gives the same answer as before.
    folder.ok("sculpt import plain.json x.obj");
    let plain = folder.ok("sculpt export plain.json plain.glb");
    assert_eq!(plain.get("left_out"), None);
}

#[test]
fn an_unknown_ending_is_refused_unless_a_format_is_given() {
    let folder = Folder::new();
    for name in ["x.fbx", "x"] {
        let error = folder.fails(&format!("sculpt export h.json {name}"));
        assert!(
            error.contains(".obj, .glb, .usd, .usda or .usdz"),
            "{error}"
        );
        assert!(!folder.0.join(name).exists());
    }
    folder.ok("sculpt export h.json x --format glb");
    assert!(fs::read(folder.0.join("x")).unwrap().starts_with(b"glTF"));
    folder.ok("sculpt export h.json x.obj");

    folder.ok("audio new song.json");
    folder.ok("audio add-pattern song.json one --bars 1");
    folder.ok("audio place-pattern song.json here --pattern one --start 0");
    let error = folder.fails("audio bounce song.json mix.mp3");
    assert!(error.contains("Cannot write a .mp3 file"), "{error}");
    folder.ok("audio bounce song.json mix.mp3 --format wav");
    folder.ok("audio bounce song.json mix.WAV");
}
