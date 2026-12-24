//! `build-episode` with a plan, a project and recordings in different folders.
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

#[path = "support/ffmpeg.rs"]
mod ffmpeg;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("liris-episode-plan-{}", uuid::Uuid::new_v4()));
        for name in ["plan/footage", "films here"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        Self(root)
    }

    fn liris(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env_remove("LIRIS_MEDIA_ROOT")
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let output = self.liris(args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn fails(&self, args: &[&str]) -> String {
        let output = self.liris(args);
        assert!(!output.status.success(), "{args:?}");
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        error["error"].as_str().unwrap().to_owned()
    }

    fn plan(&self, name: &str, plan: &Value) {
        fs::write(self.0.join(name), plan.to_string()).unwrap();
    }

    /// Two seconds of a gray picture and a tone. `tags` are FFmpeg options.
    fn record(&self, ffmpeg: &Path, name: &str, picture_seconds: &str, tags: &[&str]) {
        let status = Command::new(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-t", picture_seconds, "-i"])
            .arg("color=gray:s=64x36:r=30")
            .args(["-f", "lavfi", "-t", "2", "-i", "sine=sample_rate=48000"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
            .args(tags)
            .args(["-metadata", &format!("title={name}")])
            .arg(self.0.join("plan/footage").join(name))
            .status()
            .unwrap();
        assert!(status.success());
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn two_shots(one: &str, two: &str) -> Value {
    json!({
        "width":64, "height":36, "fps":30,
        "recordings":{"one":one,"two":two},
        "clips":[
            {"id":"first","recording":"one","start":0,"end":1},
            {"id":"second","recording":"two","start":0.5,"end":1.5}
        ]
    })
}

const FILM: &str = "films here/film.json";

#[test]
fn the_project_finds_the_footage_of_its_plan_without_an_option() {
    let Some(ffmpeg) = ffmpeg::ffmpeg() else {
        return;
    };
    let folder = Folder::new();
    folder.record(&ffmpeg, "one.mp4", "2", &[]);
    folder.record(&ffmpeg, "two.mp4", "2", &[]);

    // Without a media root, the recordings are relative to the plan.
    folder.plan(
        "plan/film.json",
        &two_shots("footage/one.mp4", "footage/two.mp4"),
    );
    let built = folder.ok(&["video", "build-episode", FILM, "plan/film.json"]);
    assert_eq!(built["media_root"], "../plan");
    let next = "liris video render-episode 'films here/film.json' FILM.mp4 --draft true";
    assert_eq!(built["next"], next);
    let film = folder.ok(&[
        "video",
        "render-episode",
        FILM,
        "FILM.mp4",
        "--draft",
        "true",
    ]);
    assert_eq!(film["frames"], 60);
    assert!(folder.0.join("films here/FILM.mp4").is_file());

    let again = folder.ok(&["video", "build-episode", FILM, "plan/film.json"]);
    assert_eq!(again["revision"], built["revision"]);
    assert_eq!(again["episode"]["changed"], json!([]));

    // A plan in another folder can go up with `..`.
    let mut other = two_shots("one.mp4", "two.mp4");
    other["media_root"] = json!("../plan/footage");
    folder.plan("films here/other-plan.json", &other);
    let other = ["films here/other.json", "films here/other-plan.json"];
    let built = folder.ok(&["video", "build-episode", other[0], other[1]]);
    assert_eq!(built["media_root"], "../plan/footage");
    folder.ok(&[
        "video",
        "render-episode",
        other[0],
        "other.mp4",
        "--to",
        "0.2",
    ]);

    let status = folder.ok(&["video", "recording-status", other[0], "one"]);
    assert_eq!(status["status"], "available");

    // The project moved: its own folder has the recordings now.
    fs::create_dir(folder.0.join("moved")).unwrap();
    for (from, to) in [
        ("films here/other.json", "moved/film.json"),
        ("plan/footage/one.mp4", "moved/one.mp4"),
        ("plan/footage/two.mp4", "moved/two.mp4"),
    ] {
        fs::rename(folder.0.join(from), folder.0.join(to)).unwrap();
    }
    folder.ok(&[
        "video",
        "render-episode",
        "moved/film.json",
        "film.mp4",
        "--draft",
        "true",
    ]);

    let gone = folder.fails(&["video", "render-episode", FILM, "x.mp4", "--draft", "true"]);
    assert!(
        gone.contains("one") && gone.contains("--media-root"),
        "{gone}"
    );
}

#[test]
fn a_dissolve_that_cannot_work_stops_the_plan() {
    let Some(ffmpeg) = ffmpeg::ffmpeg() else {
        return;
    };
    let folder = Folder::new();
    // Not each version of FFmpeg writes the tags of options such as `-color_primaries`.
    let tags = |primaries: &str| {
        format!("setparams=color_primaries={primaries}:color_trc=bt709:colorspace=bt709")
    };
    folder.record(&ffmpeg, "plain.mp4", "2", &[]);
    folder.record(&ffmpeg, "tagged.mp4", "2", &["-vf", &tags("bt709")]);
    folder.record(&ffmpeg, "wide.mp4", "2", &["-vf", &tags("bt2020")]);
    folder.record(&ffmpeg, "short.mp4", "1.1", &[]);
    let build = |name: &str, one: &str, two: &str, change: &dyn Fn(&mut Value)| {
        let mut plan = two_shots(one, two);
        plan["media_root"] = json!("footage");
        plan["clips"][0]["dissolve"] = json!(10);
        change(&mut plan);
        folder.plan("plan/film.json", &plan);
        let film = format!("{name}.json");
        folder.liris(&["video", "build-episode", &film, "plan/film.json"])
    };
    let refused = |output: Output| {
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };

    // A recording without tags counts as BT.709 in the dissolve, and its matrix is BT.601.
    for blend in ["encoded", "linear_light"] {
        let output = build(blend, "tagged.mp4", "plain.mp4", &|plan| {
            plan["clips"][0]["blend"] = json!(blend);
        });
        assert!(output.status.success(), "{output:?}");
        let built: Value = serde_json::from_slice(&output.stdout).unwrap();
        let warnings = built["episode"]["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 2, "{built}");
        for (warning, part) in warnings.iter().zip(["color matrix", "color transfer"]) {
            let warning = warning.as_str().unwrap();
            assert!(warning.contains("\"two\" (plain.mp4)"), "{warning}");
            assert!(warning.contains(part), "{warning}");
        }
        let film = format!("{blend}.json");
        let film = folder.ok(&["video", "render-episode", &film, &format!("{blend}.mp4")]);
        assert_eq!(film["frames"], 60);
    }

    let error = refused(build("wide", "tagged.mp4", "wide.mp4", &|_| {}));
    for part in ["clips[0].dissolve", "wide.mp4", "bt2020", "needs bt709"] {
        assert!(error.contains(part), "{error}");
    }

    // A chosen matrix wins over the tag, and pictures that store RGB need none.
    let odd = "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt2020nc";
    folder.record(&ffmpeg, "odd.mp4", "2", &["-vf", odd]);
    let error = refused(build("odd", "tagged.mp4", "odd.mp4", &|_| {}));
    assert!(error.contains("color matrix bt2020nc"), "{error}");
    let output = build("chosen", "tagged.mp4", "odd.mp4", &|plan| {
        plan["recordings"]["two"] = json!({"file":"odd.mp4","matrix":"bt709"});
    });
    assert!(output.status.success(), "{output:?}");
    folder.record(
        &ffmpeg,
        "direct.mp4",
        "2",
        &["-c:v", "libx264rgb", "-pix_fmt", "rgb24"],
    );
    let output = build("direct", "tagged.mp4", "direct.mp4", &|_| {});
    assert!(output.status.success(), "{output:?}");

    let error = refused(build("late", "plain.mp4", "tagged.mp4", &|plan| {
        plan["clips"][1]["start"] = json!(0);
    }));
    for part in [
        "shot \\\"second\\\"",
        "5 of 10 frames are missing",
        "start the shot at 0.167 s or later",
    ] {
        assert!(error.contains(part), "{error}");
    }
    let output = build("later", "plain.mp4", "tagged.mp4", &|plan| {
        plan["clips"][1]["start"] = json!(0.167);
    });
    assert!(output.status.success(), "{output:?}");

    // The sound is longer than the picture, so only the pictures show the problem.
    let error = refused(build("short", "short.mp4", "tagged.mp4", &|_| {}));
    for part in [
        "pictures from 0 s to 1.1 s",
        "2 of 10",
        "6 frames or shorter",
    ] {
        assert!(error.contains(part), "{error}");
    }
    let output = build("shorter", "short.mp4", "tagged.mp4", &|plan| {
        plan["clips"][0]["dissolve"] = json!(6);
    });
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn a_film_accepts_a_path_to_the_folder_of_its_project() {
    let folder = Folder::new();
    folder.ok(&["video", "new", FILM, "--width", "64", "--height", "36"]);
    let queue = ["video", "queue-episode-render", FILM, "--if-revision", "0"];
    let fails = |film: &str| {
        let queued = folder.fails(&[&queue[..], &["--filename", film]].concat());
        assert_eq!(
            folder.fails(&["video", "render-episode", FILM, film]),
            queued
        );
        queued
    };
    let absolute = folder.0.join("films here/x.mp4");
    for film in ["x.mp4", "films here/x.mp4", absolute.to_str().unwrap()] {
        // The name is right, so the next check answers.
        let error = fails(film);
        assert!(error.starts_with("Apply an approved episode"), "{error}");
    }
    for film in ["plan/x.mp4", "absent/x.mp4", "./x.mp4"] {
        let error = fails(film);
        assert!(
            error.starts_with(&format!("{film} is not in the folder of the project"))
                && error.ends_with("give only the name, x.mp4"),
            "{error}"
        );
    }
}

#[test]
fn errors_name_the_file_or_the_folder() {
    let folder = Folder::new();
    for args in [
        &["video", "render-episode", "absent.json", "x.mp4"][..],
        &["video", "run-episode-render", "absent.json", "id"],
        &["video", "list-episode-renders", "absent.json"],
        &[
            "photo",
            "create-thumbnail",
            "absent.json",
            "x.json",
            "--frame",
            "1",
        ],
    ] {
        let error = folder.fails(args);
        assert!(error.starts_with("Cannot open absent.json: "), "{error}");
    }

    folder.plan("plan/film.json", &two_shots("one.mp4", "two.mp4"));
    let error = folder.fails(&["video", "build-episode", FILM, "plan/film.json"]);
    assert!(
        error.contains("one.mp4, two.mp4") && error.contains("media_root"),
        "{error}"
    );
    folder.plan("plan/film.json", &two_shots("../one.mp4", "two.mp4"));
    let error = folder.fails(&["video", "build-episode", FILM, "plan/film.json"]);
    assert!(error.contains("root-relative"), "{error}");

    for (media_root, reason) in [
        ("../plan/absent", "absent does not exist"),
        ("../plan/film.json", "film.json is not a folder"),
        ("../plan/film.json/footage", "film.json is not a folder"),
    ] {
        let mut plan = two_shots("one.mp4", "two.mp4");
        plan["media_root"] = json!(media_root);
        folder.plan("plan/film.json", &plan);
        let error = folder.fails(&["video", "build-episode", FILM, "plan/film.json"]);
        assert!(
            error.contains(reason) && error.contains("media_root"),
            "{error}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_media_root_never_follows_a_junction() {
    let folder = Folder::new();
    fs::create_dir(folder.0.join("plan/footage/day")).unwrap();
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J", "link", "plan\\footage"])
        .current_dir(&folder.0)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let browse = |path: &str| folder.liris(&["video", "browse-recordings", "--media-root", path]);
    assert!(browse("plan/footage/day/..").status.success());
    for path in ["link", "link/day"] {
        let output = browse(path);
        assert!(!output.status.success(), "{path}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("link is a symbolic link or a junction"),
            "{error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_media_root_never_follows_a_symbolic_link() {
    let folder = Folder::new();
    let footage = folder.0.join("plan/footage");
    fs::create_dir(footage.join("day")).unwrap();
    std::os::unix::fs::symlink(&footage, folder.0.join("link")).unwrap();
    let browse = |path: &str| folder.liris(&["video", "browse-recordings", "--media-root", path]);
    assert!(browse("plan/../plan/footage").status.success());
    assert!(browse("plan/footage/day/..").status.success());
    for path in [
        "link",
        "link/day",
        "link/../plan/footage",
        "plan/../link/day",
    ] {
        let output = browse(path);
        assert!(!output.status.success(), "{path}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("link is a symbolic link"), "{error}");
    }
}

/// The straight RGBA value of a pixel in a preview of the graphics.
fn graphic_pixel(folder: &Folder, frame: &str, x: usize) -> [u8; 4] {
    let preview = folder.ok(&[
        "video",
        "preview-episode-graphics",
        FILM,
        "--frame",
        frame,
        "--if-revision",
        "1",
    ]);
    let png = STANDARD.decode(preview["png"].as_str().unwrap()).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let at = (18 * info.width as usize + x) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

#[test]
fn a_scene_shows_a_transparent_recording_over_the_film() {
    let Some(ffmpeg) = ffmpeg::ffmpeg() else {
        return;
    };
    let folder = Folder::new();
    folder.record(&ffmpeg, "one.mp4", "2", &[]);
    folder.record(&ffmpeg, "two.mp4", "2", &[]);
    fs::create_dir(folder.0.join("plan/scenes")).unwrap();
    // The left half is red and then blue. The right half is clear.
    let figure = folder.0.join("plan/scenes/figure.mov");
    let paint = |first: &str| {
        let status = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-t", "1", "-i"])
            .arg("color=c=black@0:s=64x36:r=30,format=rgba")
            .arg("-vf")
            .arg(format!(
                "drawbox=w=32:h=36:color={first}:t=fill:replace=1,drawbox=w=32:h=36:color=blue:t=fill:replace=1:enable='gte(t,0.49)'"
            ))
            .args(["-c:v", "prores_ks", "-profile:v", "4444"])
            .args(["-pix_fmt", "yuva444p10le"])
            .arg(&figure)
            .status()
            .unwrap();
        assert!(status.success());
    };
    paint("red");
    let tag = "plan/scenes/tag.json";
    folder.ok(&["video", "new", tag, "--width", "64", "--height", "36"]);
    folder.ok(&[
        "video",
        "set-timeline",
        tag,
        "--fps",
        "30",
        "--frames",
        "30",
    ]);
    folder.ok(&[
        "video",
        "place-recording",
        tag,
        "moving",
        "plan/scenes/figure.mov",
    ]);

    let mut plan = two_shots("footage/one.mp4", "footage/two.mp4");
    folder.plan("plan/film.json", &plan);
    let build = ["video", "build-episode", FILM, "plan/film.json"];
    folder.ok(&build);
    plan["graphics"] =
        json!([{"id":"tag","from":0,"to":1,"content":{"kind":"scene","file":"scenes/tag.json"}}]);
    folder.plan("plan/film.json", &plan);
    assert_eq!(folder.ok(&build)["revision"], 1);
    // The same plan changes nothing.
    assert_eq!(folder.ok(&build)["revision"], 1);

    let near = |frame: &str, x: usize, color: [u8; 4]| {
        let shown = graphic_pixel(&folder, frame, x);
        let same = shown.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 6);
        assert!(same, "frame {frame}, column {x}: {shown:?}, not {color:?}");
    };
    near("0", 8, [255, 0, 0, 255]);
    near("14", 8, [255, 0, 0, 255]);
    near("15", 8, [0, 0, 255, 255]);
    near("29", 8, [0, 0, 255, 255]);
    assert_eq!(graphic_pixel(&folder, "15", 56)[3], 0);

    let render = |name| {
        let args = ["video", "render-episode", FILM, name, "--draft", "true"];
        folder.liris(&args)
    };
    let film = render("film.mp4");
    let error = String::from_utf8_lossy(&film.stderr);
    assert!(film.status.success(), "{error}");
    // The gray film is behind the clear half.
    let picture = Command::new(&ffmpeg)
        .args(["-v", "error", "-ss", "0.7", "-i"])
        .arg(folder.0.join("films here/film.mp4"))
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap()
        .stdout;
    let size = folder.ok(&[
        "video",
        "render-episode",
        FILM,
        "part.mp4",
        "--draft",
        "true",
        "--to",
        "0.2",
    ]);
    let width = size["width"].as_u64().unwrap() as usize;
    let height = size["height"].as_u64().unwrap() as usize;
    assert_eq!(picture.len(), width * height * 3);
    let at = |x: usize| &picture[(height / 2 * width + x) * 3..][..3];
    let [figure_side, film_side] = [at(width / 4), at(width * 7 / 8)];
    assert!(
        figure_side[2] > 200 && figure_side[0] < 60,
        "{figure_side:?}"
    );
    assert!(
        film_side.iter().all(|value| value.abs_diff(128) < 12),
        "{film_side:?}"
    );

    // The recording of a scene is a source of the project, so no export replaces it.
    let copy = folder.0.join("films here/copy.mp4");
    fs::copy(&figure, &copy).unwrap();
    let error = folder.fails(&[
        "video",
        "render-episode",
        FILM,
        "copy.mp4",
        "--overwrite",
        "true",
    ]);
    assert!(error.contains("links to the file"), "{error}");
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&figure).unwrap());

    // The project keeps only a link, so a missing or a different file is an error.
    let before = fs::read(folder.0.join(FILM)).unwrap();
    paint("green");
    let error = folder.fails(&build);
    assert!(error.contains("changed in"), "{error}");
    assert_eq!(fs::read(folder.0.join(FILM)).unwrap(), before);
    fs::remove_file(&figure).unwrap();
    let error = folder.fails(&build);
    assert!(error.contains("figure.mov"), "{error}");
    let film = render("other.mp4");
    let error = String::from_utf8_lossy(&film.stderr);
    assert!(
        !film.status.success() && error.contains("figure.mov"),
        "{error}"
    );
}
