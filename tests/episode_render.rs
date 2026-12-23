use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("episode-render-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env("LIRIS_MEDIA_ROOT", &self.0)
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .arg("video")
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        serde_json::from_slice(&successful(self.run(args))).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn successful(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn episode_render_resumes_verified_originals_without_replacing_output() {
    let Some(ffmpeg) =
        std::env::var_os("LIRIS_FFMPEG").filter(|_| liris::CodecTools::discover().is_ok())
    else {
        eprintln!("Episode render requires the optional local FFmpeg environment");
        return;
    };
    let workspace = Project::new();
    for (name, color, tone) in [
        ("first.mov", "red", "0.6*sin(2*PI*330*t)|0"),
        ("last.mov", "blue", "0|0.6*sin(2*PI*440*t)"),
    ] {
        let picture = format!("color={color}:s=64x32:r=30000/1001");
        let sound = format!("aevalsrc={tone}:s=48000");
        successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &picture,
                    "-f",
                    "lavfi",
                    "-i",
                    &sound,
                    "-t",
                    "3",
                    "-c:v",
                    "libx264",
                    "-threads:v",
                    "1",
                    "-video_track_timescale",
                    "30000",
                    "-c:a",
                    "pcm_s16le",
                    name,
                ])
                .output()
                .unwrap(),
        );
    }
    let project = "review.json";
    workspace.ok(&["new", project, "--width", "64", "--height", "32"]);
    workspace.ok(&[
        "set-timeline",
        project,
        "--fps",
        "30000/1001",
        "--frames",
        "80",
    ]);
    workspace.ok(&[
        "attach-recording",
        project,
        "first.mov",
        "--if-revision",
        "1",
    ]);
    let sources = workspace.ok(&[
        "attach-recording",
        project,
        "last.mov",
        "--if-revision",
        "2",
    ]);
    let proposal = json!({
        "brief":{"audience":"After-hours guests","target_duration_us":2_002_000},
        "clips":[
            {"id":"arrival","source":{"recording":sources["recordings"][0]["id"],"start_us":0,"end_us":1_001_000},
                "reason":"Establish the entrance","transition":{"kind":"dip_to_black","duration_us":200_000}},
            {"id":"room","source":{"recording":sources["recordings"][1]["id"],"start_us":101_003,"end_us":1_602_503},
                "reason":"Reveal the room","speed":{"numerator":3,"denominator":2}},
        ],
    });
    workspace.ok(&[
        "save-episode-draft",
        project,
        "--spec",
        &proposal.to_string(),
        "--if-revision",
        "3",
    ]);
    for (id, revision) in [("arrival", "4"), ("room", "5")] {
        let decision = json!({"action":"decide","id":id,"decision":"accepted"}).to_string();
        workspace.ok(&[
            "edit-episode-choice",
            project,
            "--spec",
            &decision,
            "--if-revision",
            revision,
        ]);
    }
    workspace.ok(&["apply-episode", project, "--if-revision", "6"]);
    let job = workspace.ok(&[
        "queue-episode-render",
        project,
        "--filename",
        "master.mp4",
        "--if-revision",
        "7",
    ]);
    let id = job["job"]["id"].as_str().unwrap();
    let source = workspace.0.join("last.mov");
    let moved = workspace.0.join("moved.mov");
    fs::rename(&source, &moved).unwrap();
    let failed = workspace.ok(&["run-episode-render", project, id]);
    assert_eq!(failed["job"]["status"], "failed");
    let error = failed["job"]["error"].as_str().unwrap();
    assert!(error.contains("(last.mov) is not in"), "{error}");
    let next = failed["next"].as_str().unwrap();
    assert!(
        next.contains(&format!("run-episode-render {project} {id}")),
        "{next}"
    );
    let destination = workspace.0.join("master.mp4");
    assert!(!destination.exists());
    fs::rename(moved, source).unwrap();
    let folder = workspace.0.join("review.json.liris-episodes").join(id);
    let old_checkpoint = folder.join("picture-0000000-0000030.mp4");
    let stale = b"old color policy picture";
    fs::write(&old_checkpoint, stale).unwrap();
    fs::write(
        old_checkpoint.with_extension("mp4.json"),
        json!({"bytes": stale.len(), "sha256": format!("{:x}", Sha256::digest(stale))}).to_string(),
    )
    .unwrap();

    workspace.ok(&[
        "create",
        project,
        "rectangle",
        "newer-title",
        "--x",
        "2",
        "--y",
        "3",
        "--width",
        "4",
        "--height",
        "5",
    ]);
    let rendered = workspace.ok(&["run-episode-render", project, id]);
    let job = &rendered["job"];
    assert_eq!(job["status"], "done", "{job}");
    assert_eq!(job["revision"], 7);
    assert_eq!(job["inspection"]["frames"], 60);
    assert_eq!(job["inspection"]["samples"], 96_096);
    assert_eq!(job["inspection"]["audio_channels"], 2);
    assert!(
        job["video_cache_notice"]
            .as_str()
            .unwrap()
            .contains("color conversion")
    );
    assert_ne!(fs::read(old_checkpoint).unwrap(), stale);
    let receipt_path = folder.join("master.json");
    let mut legacy_receipt: Value =
        serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
    legacy_receipt
        .as_object_mut()
        .unwrap()
        .remove("video_policy")
        .unwrap();
    fs::write(&receipt_path, legacy_receipt.to_string()).unwrap();
    let inspect = workspace.ok(&["inspect-episode-render", project, id]);
    assert_eq!(inspect["job"], *job);
    let bytes = fs::read(&destination).unwrap();
    assert_eq!(&bytes[4..8], b"ftyp");
    let preset = workspace.ok(&["episode-delivery-preset"]);
    assert_eq!(preset["audio"]["codec"], "AAC-LC");
    let downloaded = workspace.0.join("downloaded.mp4");
    fs::copy(&destination, &downloaded).unwrap();
    let captions = workspace.0.join("captions.json");
    fs::write(
        &captions,
        r#"[{"id":"arrival","start_us":50000,"end_us":300000}]"#,
    )
    .unwrap();
    let verify = || {
        workspace.ok(&[
            "verify-episode-delivery",
            project,
            id,
            "--candidate",
            "downloaded.mp4",
            "--caption-timing",
            "captions.json",
        ])
    };
    let report = verify();
    assert_eq!(report["ready"], true, "{report}");
    assert_eq!(report["revision"], 7);
    assert_eq!(report["project_revision"], 8);
    assert_eq!(report["decode"]["audio_profile"], "LC");
    assert_eq!(report["decode"]["decoded_frames"], 60);
    assert_eq!(report["decode"]["declared_samples"], 96_096);
    assert_eq!(report["captions"]["checked"], 1);
    fs::write(
        &captions,
        r#"[{"id":"late","start_us":3000000,"end_us":4000000}]"#,
    )
    .unwrap();
    let invalid = verify();
    assert_eq!(invalid["ready"], false);
    assert_eq!(invalid["captions"]["invalid"], json!(["late"]));
    let mut modified = bytes.clone();
    *modified.last_mut().unwrap() ^= 1;
    fs::write(&downloaded, modified).unwrap();
    let invalid = verify();
    let identity = invalid["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["id"] == "output_identity")
        .unwrap();
    assert_eq!(identity["passed"], false);
    assert!(
        !workspace
            .run(&[
                "queue-episode-render",
                project,
                "--filename",
                "master.mp4",
                "--if-revision",
                "8"
            ])
            .status
            .success()
    );
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    workspace.ok(&["remove-episode-render", project, id]);
    assert_eq!(fs::read(&destination).unwrap(), bytes);

    let settings = serde_json::from_value(json!({"mix":{"dialogue_gain_db":-12.0}})).unwrap();
    liris::ProjectFile::new(workspace.0.join(project))
        .update(
            Some(8),
            liris::ProjectEdit::EpisodeAudio(Some(Box::new(settings))),
        )
        .unwrap();
    let mixed = workspace.ok(&[
        "queue-episode-render",
        project,
        "--filename",
        "mixed.mp4",
        "--if-revision",
        "9",
    ]);
    let mixed_id = mixed["job"]["id"].as_str().unwrap();
    let mixed = workspace.ok(&["run-episode-render", project, mixed_id]);
    assert_eq!(mixed["job"]["inspection"], job["inspection"]);
    let average = |filename: &str| {
        let pcm = successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args([
                    "-v",
                    "error",
                    "-i",
                    filename,
                    "-map",
                    "0:a",
                    "-f",
                    "s16le",
                    "-c:a",
                    "pcm_s16le",
                    "pipe:1",
                ])
                .output()
                .unwrap(),
        );
        let samples = pcm[4 * 4_000..4 * 14_000].chunks_exact(4);
        samples
            .map(|sample| f64::from(i16::from_le_bytes([sample[0], sample[1]])).abs())
            .sum::<f64>()
            / 10_000.0
    };
    let ratio = average("mixed.mp4") / average("master.mp4");
    assert!(
        (0.23..=0.28).contains(&ratio),
        "Expected 12 dB attenuation, got amplitude ratio {ratio}"
    );

    // The title stands still for most of its time. Its picture is made one time.
    workspace.ok(&[
        "edit-episode-graphics",
        project,
        "--spec",
        r##"{"action":"set","spec":{"id":"title","anchor":{"kind":"output","start_frame":10,"end_frame":50},"content":{"kind":"title","title":"A room"},"placement":{"x":0,"y":250,"width":1000,"height":500},"style":{"background":"#ffffff"}}}"##,
    ]);
    let film = |name: &str, options: &[&str]| {
        let mut args = vec!["render-episode", project, name];
        args.extend(options);
        workspace.ok(&args)
    };
    let one = film("one.mp4", &["--jobs", "1"]);
    let many = film("many.mp4", &["--jobs", "5"]);
    assert_eq!(one["frames"], 60);
    assert!(many["job"].is_string());
    let read = |name: &str| fs::read(workspace.0.join(name)).unwrap();
    assert_eq!(read("one.mp4"), read("many.mp4"));
    let part = film(
        "part.mp4",
        &["--from", "1", "--to", "1.5", "--draft", "true"],
    );
    assert_eq!(part["frames"], 15);
    assert!(part.get("job").is_none(), "{part}");
    let light = |name: &str| -> Vec<u64> {
        let pixels = successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args(["-v", "error", "-i", name, "-pix_fmt", "gray"])
                .args(["-f", "rawvideo", "pipe:1"])
                .output()
                .unwrap(),
        );
        pixels
            .chunks_exact(64 * 32)
            .map(|frame| frame.iter().map(|&value| u64::from(value)).sum::<u64>() / (64 * 32))
            .collect()
    };
    let [plain, titled, part] = ["mixed.mp4", "one.mp4", "part.mp4"].map(light);
    assert_eq!([plain.len(), titled.len(), part.len()], [60, 60, 15]);
    for frame in 0..60 {
        let shown = (10..50).contains(&frame);
        assert_eq!(
            titled[frame] > plain[frame] + 10,
            shown,
            "frame {frame}: {} and {}",
            plain[frame],
            titled[frame]
        );
    }
    for (frame, value) in part.iter().enumerate() {
        assert!(value.abs_diff(titled[30 + frame]) <= 4, "frame {frame}");
    }
    let refused = workspace.run(&["render-episode", project, "bad.mp4", "--from", "3"]);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("The film has 2.002 seconds"));

    // Look, change the project and look again with the same name.
    let look = ["--from", "1", "--to", "1.5", "--draft", "true"];
    let replace = ["--overwrite", "true"];
    let again = workspace.run(&[&["render-episode", project, "part.mp4"][..], &look].concat());
    assert!(String::from_utf8_lossy(&again.stderr).contains("--overwrite true"));
    film("part.mp4", &[&look[..], &replace].concat());
    let master = film("one.mp4", &replace);
    assert_ne!(master["job"], one["job"]);
    assert_eq!(read("one.mp4"), read("many.mp4"));
}

#[test]
fn centered_episode_dissolve_preserves_the_cut_clock_and_approved_audio() {
    let Some(ffmpeg) =
        std::env::var_os("LIRIS_FFMPEG").filter(|_| liris::CodecTools::discover().is_ok())
    else {
        return;
    };
    let workspace = Project::new();
    let at = |revision: &str, edit: Value| {
        workspace.run(&[
            "edit-episode-choice",
            "dissolve.json",
            "--if-revision",
            revision,
            "--spec",
            &edit.to_string(),
        ])
    };
    for (name, luma, tone, origin) in [("left.mov", 50, 330, "2"), ("right.mov", 170, 440, "3")] {
        let picture = format!(
            "nullsrc=s=32x24:r=24,geq=lum='{luma}+N/24':cb=128:cr=128,setsar=1,setparams=colorspace=bt709:range=limited:color_primaries=bt709:color_trc=iec61966-2-1"
        );
        let audio = format!("sine=frequency={tone}:sample_rate=48000");
        successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args([
                    "-v",
                    "error",
                    "-filter_threads",
                    "1",
                    "-f",
                    "lavfi",
                    "-i",
                    &picture,
                    "-f",
                    "lavfi",
                    "-i",
                    &audio,
                    "-t",
                    "12",
                    "-output_ts_offset",
                    origin,
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "0",
                    "-threads:v",
                    "1",
                    "-video_track_timescale",
                    "24000",
                    "-c:a",
                    "pcm_s16le",
                    name,
                ])
                .output()
                .unwrap(),
        );
    }
    let name = "dissolve.json";
    workspace.ok(&["new", name, "--width", "32", "--height", "24"]);
    workspace.ok(&["set-timeline", name, "--fps", "24", "--frames", "239"]);
    workspace.ok(&[
        "attach-recording",
        name,
        "left.mov",
        "--id",
        "left",
        "--if-revision",
        "1",
    ]);
    workspace.ok(&[
        "attach-recording",
        name,
        "right.mov",
        "--id",
        "right",
        "--if-revision",
        "2",
    ]);
    let proposal = json!({
        "brief":{"audience":"Dissolve test","target_duration_us":10_000_000},
        "clips":[
            {"id":"out","source":{"recording":"left","start_us":1_000_000,"end_us":8_437_500},
             "reason":"Outgoing","speed":{"numerator":3,"denominator":2}},
            {"id":"in","source":{"recording":"right","start_us":3_000_000,"end_us":5_500_000},
             "reason":"Incoming","speed":{"numerator":1,"denominator":2}}
        ]
    });
    workspace.ok(&[
        "save-episode-draft",
        name,
        "--if-revision",
        "3",
        "--spec",
        &proposal.to_string(),
    ]);
    successful(at(
        "4",
        json!({"action":"decide","id":"out","decision":"accepted"}),
    ));
    successful(at(
        "5",
        json!({"action":"decide","id":"in","decision":"accepted"}),
    ));
    workspace.ok(&["apply-episode", name, "--if-revision", "6"]);
    let render = |filename, revision| {
        let queued = workspace.ok(&[
            "queue-episode-render",
            name,
            "--if-revision",
            revision,
            "--filename",
            filename,
        ]);
        let id = queued["job"]["id"].as_str().unwrap();
        let result = workspace.ok(&["run-episode-render", name, id]);
        assert_eq!(result["job"]["status"], "done", "{result}");
        result["job"]["inspection"].clone()
    };
    let cut_inspection = render("cut.mp4", "7");
    successful(at(
        "7",
        json!({"action":"dissolve","id":"out","to":"in","frames":12}),
    ));
    let stale = at(
        "7",
        json!({"action":"dissolve","id":"out","to":"in","frames":8}),
    );
    assert!(!stale.status.success());
    let reject = at(
        "8",
        json!({"action":"decide","id":"in","decision":"rejected"}),
    );
    assert!(!reject.status.success());
    workspace.ok(&["apply-episode", name, "--if-revision", "8"]);
    let applied = workspace.ok(&["read-episode", name]);
    assert_eq!(
        applied["program"]["dissolves"][0],
        json!({"from":"out","to":"in","start_frame":113,"cut_frame":119,"end_frame":125})
    );
    let dissolved = render("dissolve.mp4", "9");
    assert_eq!(cut_inspection["frames"], dissolved["frames"]);
    assert_eq!(cut_inspection["samples"], dissolved["samples"]);
    let audio = |file| {
        successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args([
                    "-v", "error", "-i", file, "-map", "0:a:0", "-f", "s16le", "-",
                ])
                .output()
                .unwrap(),
        )
    };
    assert_eq!(audio("cut.mp4"), audio("dissolve.mp4"));
    let bit = |file, frame: u32| {
        let time = format!("{:.9}", f64::from(frame) / 24.0 - 0.000001);
        successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args([
                    "-v",
                    "error",
                    "-ss",
                    &time,
                    "-i",
                    file,
                    "-frames:v",
                    "1",
                    "-pix_fmt",
                    "gray",
                    "-f",
                    "rawvideo",
                    "-",
                ])
                .output()
                .unwrap(),
        )[0]
    };
    let a = bit("dissolve.mp4", 113);
    let b = bit("dissolve.mp4", 119);
    let c = bit("dissolve.mp4", 124);
    assert!(a + 30 < b && b + 30 < c, "{a} {b} {c}");
}

#[test]
fn episode_shot_replacement_checks_local_identity_before_staging_and_applying() {
    let Some(ffmpeg) =
        std::env::var_os("LIRIS_FFMPEG").filter(|_| liris::CodecTools::discover().is_ok())
    else {
        return;
    };
    let project = Project::new();
    for (name, color) in [("take.mov", "red"), ("alternate.mov", "blue")] {
        let spectrum = format!("color=c={color}:s=64x48:r=20:d=1");
        successful(
            Command::new(&ffmpeg)
                .current_dir(&project.0)
                .args([
                    "-v", "error", "-f", "lavfi", "-i", &spectrum, "-threads", "1", "-c:v",
                    "mjpeg", "-pix_fmt", "yuvj444p", name,
                ])
                .output()
                .unwrap(),
        );
    }
    let file = "shot.json";
    project.ok(&["new", file, "--width", "64", "--height", "48"]);
    project.ok(&["set-timeline", file, "--fps", "20", "--frames", "12"]);
    for (name, id, revision) in [
        ("take.mov", "take", "1"),
        ("alternate.mov", "alternate", "2"),
    ] {
        project.ok(&[
            "attach-recording",
            file,
            name,
            "--id",
            id,
            "--if-revision",
            revision,
        ]);
    }
    let proposal = json!({
        "brief":{"audience":"Sample","target_duration_us":600000},
        "clips":[
            {"id":"first","reason":"Keep cut","source":{"recording":"take","start_us":150000,"end_us":550000}},
            {"id":"second","reason":"Keep detail","source":{"recording":"take","start_us":0,"end_us":200000}}
        ]
    }).to_string();
    project.ok(&[
        "save-episode-draft",
        file,
        "--if-revision",
        "3",
        "--spec",
        &proposal,
    ]);
    let decide = |revision: &str, id: &str| {
        let decision = json!({"action":"decide","id":id,"decision":"accepted"}).to_string();
        project.ok(&[
            "edit-episode-choice",
            file,
            "--if-revision",
            revision,
            "--spec",
            &decision,
        ])
    };
    decide("4", "first");
    decide("5", "second");
    let original = project.ok(&["apply-episode", file, "--if-revision", "6"])["program"].clone();
    let replacement = r#"{"action":"replace_source","id":"first","source":{"recording":"alternate","start_us":200000,"end_us":600000}}"#;
    let replace = |rev: &str| {
        project.run(&[
            "edit-episode-choice",
            file,
            "--if-revision",
            rev,
            "--spec",
            replacement,
        ])
    };
    let raw = fs::read(project.0.join(file)).unwrap();
    assert!(!replace("6").status.success());
    let alternate = project.0.join("alternate.mov");
    let moved = project.0.join("away.mov");
    fs::rename(&alternate, &moved).unwrap();
    let missing = replace("7");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("is missing"));
    assert_eq!(fs::read(project.0.join(file)).unwrap(), raw);
    fs::rename(&moved, &alternate).unwrap();
    let staged: Value = serde_json::from_slice(&successful(replace("7"))).unwrap();
    assert_eq!(staged["program"], original);
    assert_eq!(staged["draft"]["choices"][0]["decision"], "pending");
    assert!(
        !project
            .run(&["apply-episode", file, "--if-revision", "8"])
            .status
            .success()
    );
    decide("8", "first");
    let saved = fs::read(project.0.join(file)).unwrap();
    let bytes = fs::read(&alternate).unwrap();
    let mut changed = bytes.clone();
    let last = changed.last_mut().unwrap();
    *last ^= 1;
    fs::write(&alternate, changed).unwrap();
    let refused = project.run(&["apply-episode", file, "--if-revision", "9"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("has changed"));
    assert_eq!(fs::read(project.0.join(file)).unwrap(), saved);
    fs::write(&alternate, bytes).unwrap();
    let approved = project.ok(&["apply-episode", file, "--if-revision", "9"])["program"].clone();
    assert_eq!(
        approved["clips"][0]["clip"]["source"]["recording"],
        "alternate"
    );
    assert_eq!(approved["clips"][1], original["clips"][1]);
    for key in ["frame_count", "sample_count", "duration_us"] {
        assert_eq!(approved[key], original[key]);
    }
    project.ok(&["undo", file, "--if-revision", "10"]);
    assert_eq!(
        project.ok(&["read-episode", file, "--if-revision", "11"])["program"],
        original
    );
    project.ok(&["review-episode-draft", file, "--if-revision", "11"]);
    let reject = r#"{"action":"decide","id":"first","decision":"rejected"}"#;
    let blocked = project.run(&[
        "edit-episode-choice",
        file,
        "--if-revision",
        "12",
        "--spec",
        reject,
    ]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("Discard"));

    fs::rename(&alternate, &moved).unwrap();
    let discard = r#"{"action":"discard_replacement","id":"first"}"#;
    let discarded = project.ok(&[
        "edit-episode-choice",
        file,
        "--if-revision",
        "12",
        "--spec",
        discard,
    ]);
    assert_eq!(
        discarded["draft"]["choices"][0]["clip"],
        original["clips"][0]["clip"]
    );
    assert_eq!(discarded["draft"]["choices"][0]["decision"], "accepted");
    project.ok(&[
        "edit-episode-choice",
        file,
        "--if-revision",
        "13",
        "--spec",
        reject,
    ]);
    let without_original = project.ok(&["apply-episode", file, "--if-revision", "14"]);
    assert_eq!(
        without_original["program"]["clips"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        without_original["program"]["clips"][0]["clip"],
        original["clips"][1]["clip"]
    );

    decide("15", "first");
    assert_eq!(
        project.ok(&["apply-episode", file, "--if-revision", "16"])["program"],
        original
    );
    let missing_again = replace("17");
    assert!(!missing_again.status.success());
    assert!(String::from_utf8_lossy(&missing_again.stderr).contains("is missing"));
    assert_eq!(
        project.ok(&["read-episode", file, "--if-revision", "17"])["program"],
        original
    );
}

fn rgb(png: &[u8]) -> Vec<[u8; 3]> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    pixels[..info.buffer_size()]
        .chunks_exact(info.color_type.samples())
        .map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect()
}

#[test]
fn thumbnail_keeps_the_pixels_size_and_provenance_of_the_frame() {
    let Some(ffmpeg) =
        std::env::var_os("LIRIS_FFMPEG").filter(|_| liris::CodecTools::discover().is_ok())
    else {
        eprintln!("Native thumbnail color proof requires optional local FFmpeg");
        return;
    };
    for (name, tags) in [
        ("untagged.mov", &[][..]),
        (
            "tagged.mov",
            &[
                "-x264-params",
                "colorprim=bt709:transfer=bt709:colormatrix=bt709:range=tv",
                "-movflags",
                "+write_colr",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-colorspace",
                "bt709",
                "-color_range",
                "tv",
            ][..],
        ),
    ] {
        let workspace = Project::new();
        successful(
            Command::new(&ffmpeg)
                .current_dir(&workspace.0)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=400x226:r=24:d=1,format=yuv444p,crop=400:225",
                    "-an",
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv444p",
                    "-threads:v",
                    "1",
                    "-video_track_timescale",
                    "12288",
                ])
                .args(tags)
                .arg(name)
                .output()
                .unwrap(),
        );
        let project = "edit.json";
        workspace.ok(&["new", project, "--width", "400", "--height", "226"]);
        workspace.ok(&[
            "set-timeline",
            project,
            "--fps",
            "24",
            "--frames",
            "24",
            "--if-revision",
            "0",
        ]);
        workspace.ok(&[
            "attach-recording",
            project,
            name,
            "--id",
            "original",
            "--if-revision",
            "1",
        ]);
        workspace.ok(&[
            "save-episode-draft", project, "--if-revision", "2", "--spec",
            r#"{"brief":{"audience":"Workshop","target_duration_us":500000},"clips":[{"id":"sample","source":{"recording":"original","start_us":0,"end_us":500000},"reason":"Compare a measured frame"}]}"#,
        ]);
        workspace.ok(&[
            "edit-episode-choice",
            project,
            "--if-revision",
            "3",
            "--spec",
            r#"{"action":"decide","id":"sample","decision":"accepted"}"#,
        ]);
        workspace.ok(&["apply-episode", project, "--if-revision", "4"]);
        let photo = |args: &[&str]| -> Value {
            let output = Command::new(env!("CARGO_BIN_EXE_liris"))
                .current_dir(&workspace.0)
                .env("LIRIS_MEDIA_ROOT", &workspace.0)
                .env(
                    "LIRIS_PREFERENCES_FILE",
                    workspace.0.join("photo-prefs.json"),
                )
                .arg("photo")
                .args(args)
                .output()
                .unwrap();
            serde_json::from_slice(&successful(output)).unwrap()
        };
        let captured = photo(&[
            "preview-thumbnail",
            project,
            "--frame",
            "4",
            "--if-revision",
            "5",
            "--output",
            "frame.png",
        ]);
        let source = &captured["source"];
        assert_eq!(source["requested_source_time"], "1/6");
        assert_eq!(source["presentation_timestamp"], 2048);
        assert_eq!(
            source["time_base"],
            json!({"numerator":1,"denominator":12288})
        );
        assert_eq!(source["width"], 400);
        assert_eq!(source["height"], 225);
        let digest = format!(
            "{:x}",
            Sha256::digest(fs::read(workspace.0.join(name)).unwrap())
        );
        assert_eq!(source["source_sha256"], digest);
        let png = fs::read(workspace.0.join("frame.png")).unwrap();
        let created = photo(&[
            "create-thumbnail",
            project,
            "cover.json",
            "--frame",
            "4",
            "--if-revision",
            "5",
            "--spec",
            r#"{"variant":"cover","width":400,"height":225}"#,
        ]);
        assert_eq!(created["thumbnail"]["frame"], *source);
        // The transfer of video must not make the cover lighter than the movie.
        photo(&["render", "cover.json", "cover.png"]);
        let cover = fs::read(workspace.0.join("cover.png")).unwrap();
        assert_eq!(rgb(&cover), rgb(&png), "{name}");
        let checked = photo(&[
            "check-thumbnail",
            "cover.json",
            project,
            "--if-revision",
            "0",
        ]);
        assert_eq!(checked["thumbnail"]["frame_asset_current"], true);
        assert_eq!(checked["thumbnail"]["episode_revision_current"], true);
        assert_eq!(checked["thumbnail"]["original"], "available");
        assert_eq!(
            checked["thumbnail"]["provenance"]["frame_asset"],
            created["thumbnail"]["frame_asset"]
        );
    }
}
