//! `build-episode` with a plan, a project and recordings in different folders.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};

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

fn ffmpeg() -> Option<PathBuf> {
    std::env::var_os("LIRIS_FFMPEG")
        .filter(|_| liris::CodecTools::discover().is_ok())
        .map(PathBuf::from)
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
    let Some(ffmpeg) = ffmpeg() else { return };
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
    let Some(ffmpeg) = ffmpeg() else { return };
    let folder = Folder::new();
    let tags = |primaries: &'static str, transfer: &'static str| {
        [
            "-color_primaries",
            primaries,
            "-color_trc",
            transfer,
            "-colorspace",
            "bt709",
        ]
    };
    folder.record(&ffmpeg, "plain.mp4", "2", &[]);
    folder.record(&ffmpeg, "tagged.mp4", "2", &tags("bt709", "bt709"));
    folder.record(&ffmpeg, "wide.mp4", "2", &tags("bt2020", "bt709"));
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

    // A recording without a tag counts as BT.709.
    for blend in ["encoded", "linear_light"] {
        let output = build(blend, "tagged.mp4", "plain.mp4", &|plan| {
            plan["clips"][0]["blend"] = json!(blend);
        });
        assert!(output.status.success(), "{output:?}");
        let built: Value = serde_json::from_slice(&output.stdout).unwrap();
        let warnings = built["episode"]["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{built}");
        let warning = warnings[0].as_str().unwrap();
        assert!(warning.contains("\"two\" (plain.mp4)"), "{warning}");
        let film = format!("{blend}.json");
        let film = folder.ok(&["video", "render-episode", &film, &format!("{blend}.mp4")]);
        assert_eq!(film["frames"], 60);
    }

    let error = refused(build("wide", "tagged.mp4", "wide.mp4", &|_| {}));
    for part in ["clips[0].dissolve", "wide.mp4", "bt2020", "needs bt709"] {
        assert!(error.contains(part), "{error}");
    }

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
    folder.ok(&["video", "new", FILM]);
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

#[test]
fn a_scene_with_a_recording_does_not_break_the_episode() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let folder = Folder::new();
    folder.record(&ffmpeg, "one.mp4", "2", &[]);
    folder.record(&ffmpeg, "two.mp4", "2", &[]);
    let tag = "plan/tag.json";
    folder.ok(&["video", "new", tag, "--width", "64", "--height", "36"]);
    folder.ok(&[
        "video",
        "set-timeline",
        tag,
        "--fps",
        "30",
        "--frames",
        "10",
    ]);
    let place = ["video", "place-recording", tag, "moving"];
    folder.ok(&[&place[..], &["plan/footage/one.mp4", "--frames", "10"]].concat());

    let mut plan = two_shots("footage/one.mp4", "footage/two.mp4");
    folder.plan("plan/film.json", &plan);
    let build = ["video", "build-episode", FILM, "plan/film.json"];
    folder.ok(&build);
    let before = fs::read(folder.0.join(FILM)).unwrap();
    plan["graphics"] =
        json!([{"id":"tag","from":0,"to":0.3,"content":{"kind":"scene","file":"tag.json"}}]);
    folder.plan("plan/film.json", &plan);
    let error = folder.fails(&build);
    assert!(error.contains("in the layer \"moving\""), "{error}");
    let read = || folder.ok(&["video", "read-episode", FILM])["revision"].clone();
    assert_eq!(read(), 0);
    let graphic = json!({"action":"set","spec":{"id":"tag",
        "anchor":{"kind":"output","start_frame":0,"end_frame":9},
        "content":{"kind":"scene","file":"plan/tag.json"}}});
    let spec = graphic.to_string();
    let error = folder.fails(&["video", "edit-episode-graphics", FILM, "--spec", &spec]);
    assert!(error.contains("in the layer \"moving\""), "{error}");
    assert_eq!(read(), 0);
    assert_eq!(fs::read(folder.0.join(FILM)).unwrap(), before);
}
