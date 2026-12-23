//! Linked footage as a picture layer. Each source picture spells its own frame number.
use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};

#[path = "support/ffmpeg.rs"]
mod ffmpeg;

const WIDTH: usize = 80;
const HEIGHT: usize = 40;
const BITS: usize = 10;

struct Workspace(PathBuf);

impl Workspace {
    /// Without a local FFmpeg there is nothing to test.
    fn new() -> Option<(Self, PathBuf)> {
        let ffmpeg = ffmpeg::ffmpeg()?;
        let directory =
            std::env::temp_dir().join(format!("footage-layer-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Some((Self(fs::canonicalize(directory).unwrap()), ffmpeg))
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env_remove("LIRIS_MEDIA_ROOT")
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .arg("video")
            .args(args)
            .output()
            .unwrap()
    }

    fn video(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], reason: &str) {
        let output = self.run(args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(reason),
            "{args:?}: {error}"
        );
    }

    fn project(&self, fps: &str, frames: &str) {
        self.video(&["new", "edit.json", "--width", "80", "--height", "40"]);
        self.video(&[
            "set-timeline",
            "edit.json",
            "--fps",
            fps,
            "--frames",
            frames,
        ]);
    }

    fn frame(&self, frame: u32) -> Picture {
        let name = format!("still-{}.png", uuid::Uuid::new_v4());
        self.video(&["render", "edit.json", &name, "--frame", &frame.to_string()]);
        Picture::read(&self.0.join(name))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Picture(Vec<u8>);

impl Picture {
    fn read(path: &Path) -> Self {
        let mut reader = png::Decoder::new(Cursor::new(fs::read(path).unwrap()))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width as usize, info.height as usize), (WIDTH, HEIGHT));
        Self(pixels)
    }

    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        self.0[(y * WIDTH + x) * 4..][..4].try_into().unwrap()
    }

    /// Reads the frame number from the row of light and dark columns.
    fn number(&self) -> u32 {
        (0..BITS)
            .map(|bit| u32::from(self.at(bit * 8 + 4, 20)[0] > 128) << bit)
            .sum()
    }
}

/// Encodes numbered pictures with reordered frames and short groups.
fn recording(directory: &Path, ffmpeg: &Path, name: &str, fps: &str, frames: u32) {
    let raw = directory.join("numbers.rgb");
    let mut file = std::io::BufWriter::new(fs::File::create(&raw).unwrap());
    for frame in 0..frames {
        let row: Vec<u8> = (0..WIDTH)
            .flat_map(|x| [if frame >> (x / 8) & 1 == 1 { 235 } else { 20 }; 3])
            .collect();
        file.write_all(&row.repeat(HEIGHT)).unwrap();
    }
    drop(file);
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24"])
        .args(["-video_size", "80x40", "-framerate", fps, "-i"])
        .arg(&raw)
        .args(["-c:v", "libx264", "-crf", "4", "-g", "25", "-bf", "3"])
        .args(["-pix_fmt", "yuv420p"])
        .arg(directory.join(name))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    fs::remove_file(raw).unwrap();
}

#[test]
fn footage_shows_the_exact_source_picture_on_every_frame() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    recording(&space.0, &ffmpeg, "numbers.mp4", "60", 240);
    space.project("60", "120");
    let placed = space.video(&[
        "place-recording",
        "edit.json",
        "shot",
        "numbers.mp4",
        "--start",
        "4",
        "--from",
        "70",
        "--to",
        "169",
    ]);
    assert_eq!(placed["recording"], "numbers");
    assert_eq!(
        [
            &placed["start"],
            &placed["end"],
            &placed["from"],
            &placed["to"]
        ],
        [&json!(4), &json!(104), &json!(70), &json!(169)]
    );
    assert_eq!(placed["recording_frames"], 240);
    space.video(&["render", "edit.json", "frames", "--format", "sequence"]);
    for frame in 0..120_u32 {
        let picture = Picture::read(&space.0.join(format!("frames/frame_{:05}.png", frame + 1)));
        if (4..104).contains(&frame) {
            assert_eq!(picture.number(), frame + 66, "frame {frame}");
        } else {
            assert_eq!(picture.at(4, 20)[3], 0, "frame {frame}");
        }
    }
    // A still starts its own decoder in the middle of a group.
    for frame in [4, 37, 103] {
        assert_eq!(space.frame(frame).number(), frame + 66);
    }
    let bytes = fs::metadata(space.0.join("edit.json")).unwrap().len();
    assert!(bytes < 40_000, "the project holds {bytes} bytes");
}

#[test]
fn footage_follows_cuts_masks_and_compositions() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    recording(&space.0, &ffmpeg, "numbers.mp4", "60", 120);
    space.project("60", "150");
    space.video(&[
        "place-recording",
        "edit.json",
        "shot",
        "numbers.mp4",
        "--from",
        "20",
        "--frames",
        "60",
    ]);
    space.video(&[
        "split-layer",
        "edit.json",
        "shot",
        "second",
        "--frame",
        "30",
    ]);
    space.video(&["move-span", "edit.json", "second", "--start", "50"]);
    assert_eq!(space.frame(29).number(), 49);
    assert_eq!(space.frame(50).number(), 50);
    space.video(&["slip", "edit.json", "second", "--frames", "10"]);
    assert_eq!(space.frame(50).number(), 60);
    space.video(&[
        "set-span",
        "edit.json",
        "second",
        "--start",
        "45",
        "--end",
        "80",
    ]);
    assert_eq!(space.frame(45).number(), 55);
    space.refused(
        &[
            "set-span",
            "edit.json",
            "second",
            "--start",
            "45",
            "--end",
            "150",
        ],
        "exceeds its source",
    );
    space.refused(
        &[
            "remove-recording",
            "edit.json",
            "numbers",
            "--if-revision",
            "6",
        ],
        "used by footage layer",
    );

    // Half speed, placed in a batch and changed later. Every picture shows twice.
    space.video(&["apply", "edit.json", r#"[
        {"op":"place_recording","id":"slow","recording":"numbers","start":90,"from":100,"to":109,"rate":50}
    ]"#]);
    assert_eq!(
        [93, 109].map(|frame| space.frame(frame).number()),
        [101, 109]
    );
    space.video(&["retime-clip", "edit.json", "slow", "--rate", "200"]);
    assert_eq!(
        [90, 94].map(|frame| space.frame(frame).number()),
        [100, 108]
    );
    assert_eq!(space.frame(95).at(4, 20)[3], 0);
    space.refused(
        &[
            "retime-clip",
            "edit.json",
            "slow",
            "--rate",
            "50",
            "--duration",
            "whole-frames",
        ],
        "no duration",
    );

    // Half opacity, inside a clip group, inside a composition that starts later.
    space.video(&[
        "apply",
        "edit.json",
        r#"[
        {"op":"delete","id":"second"},{"op":"delete","id":"slow"},
        {"op":"set","id":"shot","opacity":0.5},
        {"op":"create","id":"window","kind":"rectangle","x":16,"y":0,"width":64,"height":40},
        {"op":"group","id":"masked","members":["shot","window"]},
        {"op":"clip","id":"masked","mask":"window"}
    ]"#,
    ]);
    let picture = space.frame(9);
    assert_eq!(picture.at(4, 20)[3], 0);
    assert_eq!(picture.at(36, 20)[3], 128);
    assert_eq!(picture.number() >> 2, 29 >> 2);

    // The same clip and mask inside a composition that starts at frame 40.
    space.video(&["undo", "edit.json"]);
    space.video(&["delete", "edit.json", "second"]);
    space.video(&["delete", "edit.json", "slow"]);
    space.video(&[
        "precompose",
        "edit.json",
        "scene",
        "scene-1",
        "--layer",
        "shot",
        "--name",
        "Scene",
    ]);
    space.video(&["move-span", "edit.json", "scene-1", "--start", "40"]);
    assert_eq!(space.frame(49).number(), 29);
    space.video(&[
        "edit-composition",
        "edit.json",
        "scene",
        r#"[
        {"op":"create","id":"window","kind":"rectangle","x":16,"y":0,"width":64,"height":40},
        {"op":"group","id":"masked","members":["shot","window"]},
        {"op":"clip","id":"masked","mask":"window"}
    ]"#,
    ]);
    let picture = space.frame(49);
    assert_eq!(picture.at(4, 20)[3], 0);
    assert_eq!(picture.number(), 29 >> 2 << 2);
}

#[test]
fn footage_keeps_time_when_frame_rates_differ_and_explains_missing_files() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    recording(&space.0, &ffmpeg, "slow.mp4", "24000/1001", 100);
    space.project("60", "200");
    space.video(&[
        "place-recording",
        "edit.json",
        "shot",
        "slow.mp4",
        "--from",
        "50",
    ]);
    for frame in [0_u32, 1, 2, 3, 77, 141] {
        let expected = f64::from(frame + 50) / 60.0 * 24_000.0 / 1001.0;
        assert_eq!(space.frame(frame).number(), expected as u32, "{frame}");
    }
    let film = space.0.join("slow.mp4");
    let away = space.0.join("elsewhere");
    fs::create_dir(&away).unwrap();
    fs::rename(&film, away.join("slow.mp4")).unwrap();
    space.refused(
        &["render", "edit.json", "gone.png", "--frame", "3"],
        "--media-root",
    );
    space.video(&[
        "render",
        "edit.json",
        "found.png",
        "--frame",
        "3",
        "--media-root",
        "elsewhere",
    ]);
    let mut bytes = fs::read(away.join("slow.mp4")).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&film, bytes).unwrap();
    space.refused(
        &["render", "edit.json", "changed.png", "--frame", "3"],
        "has changed",
    );
    space.refused(&["place-recording", "edit.json", "two", "other"], "slow");
}

#[test]
fn footage_plays_backward_and_shows_a_part_of_the_picture() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    recording(&space.0, &ffmpeg, "numbers.mp4", "60", 200);
    space.project("60", "120");
    let placed = space.video(&[
        "place-recording",
        "edit.json",
        "shot",
        "numbers.mp4",
        "--from",
        "50",
        "--to",
        "149",
        "--reverse",
        "true",
    ]);
    assert_eq!([&placed["from"], &placed["to"]], [&json!(149), &json!(50)]);
    space.video(&["render", "edit.json", "frames", "--format", "sequence"]);
    for frame in 0..100_u32 {
        let picture = Picture::read(&space.0.join(format!("frames/frame_{:05}.png", frame + 1)));
        assert_eq!(picture.number(), 149 - frame, "frame {frame}");
    }
    // The other direction shows the same range.
    space.video(&["retime-clip", "edit.json", "shot", "--rate", "50"]);
    assert_eq!(space.frame(0).number(), 50);
    assert_eq!(space.frame(100).number(), 100);

    // The right half keeps its place. Then it fills the board.
    space.video(&["crop-recording", "edit.json", "shot", "40,0,40,40"]);
    let half = space.frame(100);
    assert_eq!(half.at(36, 20)[3], 0);
    assert_eq!(half.number() >> 5, 100 >> 5);
    space.refused(
        &["crop-recording", "edit.json", "shot", "40,0,41,40"],
        "80x40",
    );
    space.video(&["crop-recording", "edit.json", "shot", "none"]);
    assert_eq!(space.frame(100).number(), 100);
}

#[test]
fn an_export_never_replaces_a_recording_of_its_project() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    fs::create_dir(space.0.join("media")).unwrap();
    recording(&space.0.join("media"), &ffmpeg, "take.mp4", "60", 30);
    recording(&space.0, &ffmpeg, "own.mp4", "60", 30);
    let takes = ["media/take.mp4", "own.mp4"].map(|name| fs::read(space.0.join(name)).unwrap());
    space.project("60", "20");
    space.video(&["place-recording", "edit.json", "shot", "own.mp4"]);
    // A source of an episode does not have to be in the cut.
    space.video(&[
        "attach-recording",
        "edit.json",
        "take.mp4",
        "--id",
        "take",
        "--media-root",
        "media",
    ]);
    for target in ["media/take.mp4", "own.mp4"] {
        space.refused(
            &["render", "edit.json", target, "--overwrite", "true"],
            "edit.json links to the file",
        );
    }
    let now = ["media/take.mp4", "own.mp4"].map(|name| fs::read(space.0.join(name)).unwrap());
    assert!(now == takes);
    for _ in 0..2 {
        space.video(&["render", "edit.json", "film.mp4", "--overwrite", "true"]);
    }
}

const X264: [&str; 3] = ["libx264", "-crf", "4"];

/// Half a second of one red, 1280 pixels wide. `matrix` is an FFmpeg filter that writes it.
fn red(space: &Workspace, ffmpeg: &Path, name: &str, matrix: &str, codec: &[&str]) {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg(format!(
            "color=0xC82828:s=1280x720:r=30:d=0.5,format=rgb24,{matrix}"
        ))
        .args(["-f", "lavfi", "-t", "0.5", "-i", "sine=sample_rate=48000"])
        .args(["-c:a", "aac", "-c:v"])
        .args(codec)
        .arg(space.0.join(name))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// How far a pixel is from the red of the recording.
fn away_from_red(pixel: &[u8]) -> u8 {
    let red = [200, 40, 40];
    let far = pixel.iter().zip(red).map(|(a, b): (&u8, u8)| a.abs_diff(b));
    far.max().unwrap()
}

#[test]
fn a_recording_has_the_same_colors_in_a_layer_and_in_an_episode() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    // What FFmpeg writes from pictures, and a file that lost its tag.
    red(&space, &ffmpeg, "plain.mp4", "format=yuv420p", &X264);
    red(
        &space,
        &ffmpeg,
        "lost.mp4",
        "scale=out_color_matrix=bt709,format=yuv420p,setparams=colorspace=unknown",
        &X264,
    );
    red(
        &space,
        &ffmpeg,
        "tagged.mp4",
        "scale=out_color_matrix=bt709,format=yuv420p,setparams=colorspace=unknown",
        // Older FFmpeg versions write a tag only if x264 gets it by name.
        &[&X264[..], &["-x264-params", "colormatrix=bt709"]].concat(),
    );
    // It stores red, green and blue, so it needs no matrix and no tag.
    red(&space, &ffmpeg, "direct.mov", "null", &["qtrle"]);
    let mut films = 0;
    let mut colors = |file: &str, matrix: &str| {
        films += 1;
        let layer = format!("layer-{films}.json");
        space.video(&["new", &layer, "--width", "80", "--height", "40"]);
        space.video(&["set-timeline", &layer, "--fps", "30", "--frames", "4"]);
        let place = ["place-recording", &layer, "shot", file, "--width", "80"];
        let placed = space.video(&[&place[..], &["--matrix", matrix]].concat());
        let still = format!("still-{films}.png");
        space.video(&["render", &layer, &still, "--frame", "1"]);
        let still = Picture::read(&space.0.join(still)).at(40, 20);

        let plan = json!({
            "width":80,"height":40,"fps":30,
            "recordings":{"red":{"file":file,"matrix":matrix}},
            "clips":[{"recording":"red","start":0,"end":0.4}]
        });
        fs::write(space.0.join("plan.json"), plan.to_string()).unwrap();
        let episode = format!("episode-{films}.json");
        let built = space.video(&["build-episode", &episode, "plan.json"]);
        let film = format!("film-{films}.mp4");
        space.video(&["render-episode", &episode, &film]);
        let film = Command::new(&ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(space.0.join(film))
            .args(["-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
            .output()
            .unwrap()
            .stdout;
        let film = &film[(20 * WIDTH + 40) * 3..][..3];
        let warned = !placed["warning"].is_null();
        assert_eq!(warned, !built["episode"]["warnings"].is_null(), "{built}");
        (away_from_red(&still[..3]), away_from_red(film), warned)
    };
    for (file, matrix, right, warned) in [
        ("plain.mp4", "auto", true, true),
        ("plain.mp4", "bt601", true, false),
        ("plain.mp4", "bt709", false, false),
        ("lost.mp4", "auto", false, true),
        ("lost.mp4", "bt709", true, false),
        ("tagged.mp4", "auto", true, false),
        ("tagged.mp4", "bt601", false, false),
        ("direct.mov", "auto", true, false),
        ("direct.mov", "bt709", true, false),
    ] {
        let (layer, film, warning) = colors(file, matrix);
        let case = format!("{file} as {matrix}: layer {layer}, film {film}");
        assert_eq!([layer <= 4, film <= 4], [right, right], "{case}");
        assert_eq!(warning, warned, "{case}");
    }
}

#[test]
fn the_matrix_of_a_linked_recording_changes_with_a_command_or_a_plan() {
    let Some((space, ffmpeg)) = Workspace::new() else {
        return;
    };
    red(&space, &ffmpeg, "red.mp4", "format=yuv420p", &X264);
    let build = |recording: Value| {
        let plan = json!({
            "width":80,"height":40,"fps":30,"recordings":{"red":recording},
            "clips":[{"recording":"red","start":0,"end":0.4}]
        });
        fs::write(space.0.join("plan.json"), plan.to_string()).unwrap();
        space.video(&["build-episode", "edit.json", "plan.json"])
    };
    let matrix = || {
        let listed = space.video(&["list-recordings", "edit.json"]);
        listed["recordings"][0]["matrix"].clone()
    };
    let revision = build(json!("red.mp4"))["revision"].to_string();
    assert_eq!(matrix(), Value::Null);
    let set = ["set-recording-matrix", "edit.json", "red"];
    let set = |value: &str, revision: &str| {
        space.video(&[&set[..], &[value, "--if-revision", revision]].concat())["revision"]
            .to_string()
    };
    let revision = set("bt709", &revision);
    assert_eq!(matrix(), "bt709");
    // A plan that does not name the matrix keeps it, and then nothing differs.
    let same = build(json!("red.mp4"));
    assert_eq!(same["episode"]["changed"], json!([]));
    assert_eq!(same["revision"].to_string(), revision);
    let changed = build(json!({"file":"red.mp4","matrix":"auto"}));
    assert_eq!(changed["episode"]["changed"], json!(["recording red"]));
    assert_eq!(matrix(), Value::Null);
    set("bt601", &changed["revision"].to_string());
    assert_eq!(matrix(), "bt601");

    space.refused(
        &[
            "place-recording",
            "edit.json",
            "shot",
            "red",
            "--matrix",
            "bt709",
        ],
        "set-recording-matrix",
    );
    space.refused(
        &[
            "set-recording-matrix",
            "edit.json",
            "red",
            "bt2020",
            "--if-revision",
            "9",
        ],
        "",
    );
}
