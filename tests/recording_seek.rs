use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("recording-seek-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    fn liris(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env("LIRIS_MEDIA_ROOT", &self.0)
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .args(["video"])
            .args(args)
            .output()
            .unwrap()
    }

    fn video(&self, args: &[&str]) -> Value {
        serde_json::from_slice(&okay(self.liris(args))).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn okay(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn failure(output: Output, message: &str) {
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(message),
        "{output:?}"
    );
}

fn mark(frame: u32) -> [u8; 3] {
    let mut color = [35; 3];
    color[frame as usize % 3] = 220;
    color
}

fn sound_sample(index: u64) -> [u8; 4] {
    let sample = |stride| ((((index * stride) % 32_749) as i32 - 16_374) as i16).to_le_bytes();
    let [left_lsb, left_msb] = sample(17);
    let [right_lsb, right_msb] = sample(43);
    [left_lsb, left_msb, right_lsb, right_msb]
}

fn sources(directory: &Path, ffmpeg: &Path) {
    let mut picture = fs::File::create(directory.join("picture.rgb")).unwrap();
    for frame in 0..210 {
        picture.write_all(&mark(frame).repeat(48 * 24)).unwrap();
    }
    let mut sound = fs::File::create(directory.join("sound.pcm")).unwrap();
    let mut buffer = Vec::with_capacity(48_000 * 4);
    for second in 0..12 {
        for sample in second * 48_000..(second + 1) * 48_000 {
            buffer.extend_from_slice(&sound_sample(sample));
        }
        sound.write_all(&buffer).unwrap();
        buffer.clear();
    }
    for (name, rate, filter) in [
        ("fixed.mov", "30", "null"),
        ("fractional.mov", "30000/1001", "null"),
        ("variable.mov", "30", "setpts=N+floor(N/2)"),
    ] {
        okay(
            Command::new(ffmpeg)
                .current_dir(directory)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "rgb24",
                    "-video_size",
                    "48x24",
                    "-framerate",
                    rate,
                    "-i",
                    "picture.rgb",
                    "-f",
                    "s16le",
                    "-ar",
                    "48000",
                    "-ac",
                    "2",
                    "-i",
                    "sound.pcm",
                    "-vf",
                    filter,
                    "-fps_mode",
                    "vfr",
                    "-enc_time_base",
                    "demux",
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv444p",
                    "-threads:v",
                    "1",
                    "-g",
                    "48",
                    "-bf",
                    "3",
                    "-sc_threshold",
                    "0",
                    "-video_track_timescale",
                    "30000",
                    "-c:a",
                    "pcm_s16le",
                    "-shortest",
                    name,
                ])
                .output()
                .unwrap(),
        );
    }
    okay(
        Command::new(ffmpeg)
            .current_dir(directory)
            .args([
                "-v",
                "error",
                "-i",
                "fixed.mov",
                "-itsoffset",
                "0.375",
                "-t",
                "1",
                "-f",
                "s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-i",
                "sound.pcm",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-c",
                "copy",
                "late-audio.mov",
            ])
            .output()
            .unwrap(),
    );
}

fn assert_preview(result: &Value, frame: u32, timestamp: u64, first_sample: u64) {
    let picture = &result["picture"];
    assert_eq!(picture["timestamp"], timestamp);
    assert_eq!(picture["time_base"]["numerator"], 1);
    assert_eq!(picture["time_base"]["denominator"], 30_000);
    let png = STANDARD.decode(picture["png"].as_str().unwrap()).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels).unwrap();
    for (&actual, expected) in pixels[..3].iter().zip(mark(frame)) {
        assert!((i16::from(actual) - i16::from(expected)).abs() < 8);
    }

    let sound = &result["sound"];
    assert_eq!(sound["sample_rate"], 48_000);
    assert_eq!(sound["channels"], 2);
    assert_eq!(sound["start_sample"], first_sample);
    assert_eq!(sound["sample_count"], 2_400);
    let wav = STANDARD.decode(sound["wav"].as_str().unwrap()).unwrap();
    assert_eq!(wav.len(), 44 + 4 * 2_400);
    let expected: Vec<_> = (first_sample..first_sample + 2_400)
        .flat_map(sound_sample)
        .collect();
    assert!(
        wav[44..] == expected,
        "Audio samples do not match from sample {first_sample}"
    );
}

#[test]
fn recording_seek_keeps_fractional_frames_and_audio_on_the_same_clock() {
    let discovered = std::env::var_os("LIRIS_FFMPEG").map(PathBuf::from);
    let Some(ffmpeg) = discovered.filter(|_| liris::CodecTools::discover().is_ok()) else {
        eprintln!("Recording seeks require the optional local FFmpeg environment");
        return;
    };
    let workspace = Workspace::new();
    sources(&workspace.0, &ffmpeg);
    let project = "project.json";
    workspace.video(&["new", project, "--width", "64", "--height", "32"]);
    workspace.video(&[
        "set-timeline",
        project,
        "--fps",
        "30000/1001",
        "--frames",
        "210",
    ]);
    let mut revision = 1;
    for (file, timeline) in [("fixed.mov", 0), ("fractional.mov", 1), ("variable.mov", 2)] {
        let linked = workspace.video(&[
            "attach-recording",
            project,
            file,
            "--if-revision",
            &revision.to_string(),
        ]);
        revision += 1;
        let revision_text = revision.to_string();
        let id = linked["recordings"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap();
        let before = fs::read(workspace.0.join(project)).unwrap();
        for frame in [3_u32, 98, 205] {
            let timestamp = match timeline {
                0 => u64::from(frame) * 1_000,
                1 => u64::from(frame) * 1_001,
                _ => u64::from(frame + frame / 2) * 1_000,
            };
            // Request close to the next frame. This catches nearest-frame
            // rounding and tests both lengths of variable-rate gaps.
            let after_frame = timestamp
                + if timeline == 2 && frame % 2 == 1 {
                    1700
                } else {
                    850
                };
            let seconds = format!("{after_frame}/30000");
            let result = workspace.video(&[
                "preview-recording",
                project,
                id,
                "--time",
                &seconds,
                "--duration-ms",
                "50",
                "--if-revision",
                &revision_text,
            ]);
            let first_sample = (after_frame * 48_000).div_ceil(30_000);
            assert_preview(&result, frame, timestamp, first_sample);
        }
        if timeline == 1 {
            let frame = 99_u64;
            let result = workspace.video(&[
                "preview-recording",
                project,
                id,
                "--frame",
                "99",
                "--duration-ms",
                "50",
                "--if-revision",
                &revision_text,
            ]);
            assert_preview(
                &result,
                frame as u32,
                frame * 1_001,
                (frame * 1_001 * 48_000).div_ceil(30_000),
            );
            let expected = STANDARD
                .decode(result["picture"]["png"].as_str().unwrap())
                .unwrap();
            let png = okay(workspace.liris(&[
                "preview-recording",
                project,
                id,
                "--frame",
                "99",
                "--output",
                "png",
                "--if-revision",
                &revision_text,
            ]));
            assert_eq!(expected, png);
        }
        failure(
            workspace.liris(&[
                "preview-recording",
                project,
                id,
                "--time",
                "0",
                "--if-revision",
                "0",
            ]),
            "revision",
        );
        failure(
            workspace.liris(&[
                "preview-recording",
                project,
                id,
                "--time",
                "0",
                "--duration-ms",
                "2001",
                "--if-revision",
                &revision_text,
            ]),
            "2000",
        );
        let path = workspace.0.join(file);
        let moved = workspace.0.join("moved.mov");
        fs::rename(&path, &moved).unwrap();
        failure(
            workspace.liris(&[
                "preview-recording",
                project,
                id,
                "--time",
                "0",
                "--if-revision",
                &revision_text,
            ]),
            "is not in",
        );
        fs::rename(&moved, &path).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        failure(
            workspace.liris(&[
                "preview-recording",
                project,
                id,
                "--time",
                "0",
                "--if-revision",
                &revision_text,
            ]),
            "has changed",
        );
        assert_eq!(fs::read(workspace.0.join(project)).unwrap(), before);
    }
    let linked = workspace.video(&[
        "attach-recording",
        project,
        "late-audio.mov",
        "--if-revision",
        &revision.to_string(),
    ]);
    let id = linked["recordings"].as_array().unwrap().last().unwrap()["id"]
        .as_str()
        .unwrap();
    let revision = (revision + 1).to_string();
    let wav = |seconds| {
        okay(workspace.liris(&[
            "preview-recording",
            project,
            id,
            "--time",
            seconds,
            "--duration-ms",
            "50",
            "--if-revision",
            &revision,
            "--output",
            "wav",
        ]))
    };
    for seconds in ["0.25", "3.5"] {
        assert!(wav(seconds)[44..].iter().all(|&byte| byte == 0));
    }
    let crossing = wav("0.35");
    let onset = 44 + 1_200 * 4;
    assert!(crossing[44..onset].iter().all(|&byte| byte == 0));
    let expected: Vec<_> = (0..1_200).flat_map(sound_sample).collect();
    assert!(crossing[onset..] == expected);
}

#[test]
fn recording_time_parses_exact_seconds_without_float_rounding() {
    use liris::recordings::RecordingTime;
    assert_eq!(
        "0.000000001".parse::<RecordingTime>().unwrap(),
        "1/1000000000".parse().unwrap()
    );
    assert_eq!(
        "3.003".parse::<RecordingTime>().unwrap(),
        "3003/1000".parse().unwrap()
    );
    for invalid in ["1/0", "-0.5", "NaN", "1e3", "0.0000000001"] {
        assert!(invalid.parse::<RecordingTime>().is_err());
    }
}
