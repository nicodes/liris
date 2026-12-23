use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Cursor, ErrorKind, Write};
use std::path::PathBuf;
use std::process::{self, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "support/synthetic_font.rs"]
#[allow(dead_code)]
mod synthetic_font;

struct Exchange(PathBuf);

impl Exchange {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("liris-interop-{}-{sequence}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create {}: {error}", path.display()),
            }
        }
    }

    fn call(&self, args: &[&str], stdin: Option<&[u8]>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_liris"));
        command.current_dir(&self.0).args(args);
        if let Some(input) = stdin {
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("start agent CLI");
            child.stdin.take().unwrap().write_all(input).unwrap();
            return child.wait_with_output().unwrap();
        }
        command.output().expect("start agent CLI")
    }

    fn bytes(&self, args: &[&str], stdin: Option<&[u8]>) -> Vec<u8> {
        let result = self.call(args, stdin);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_slice(&self.bytes(args, None)).unwrap()
    }

    fn reject(&self, args: &[&str], message: &str) {
        let result = self.call(args, None);
        assert!(!result.status.success(), "{args:?} succeeded");
        let error: Value = serde_json::from_slice(&result.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{args:?}: {error}"
        );
    }

    fn read(&self, path: &str) -> Vec<u8> {
        fs::read(self.0.join(path)).unwrap()
    }

    fn write(&self, path: &str, data: &[u8]) {
        fs::write(self.0.join(path), data).unwrap();
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    assert_eq!(frame.bit_depth, png::BitDepth::Eight);
    pixels.truncate(frame.buffer_size());
    (frame.width, frame.height, pixels)
}

#[test]
fn canvas_embedded_font_and_resolved_color_travel_through_draw_photo_and_video() {
    let files = Exchange::new();
    let design = "signal.json";
    for (workspace, verb) in [
        ("canvas", "add-text"),
        ("draw", "export"),
        ("photo", "import"),
        ("video", "import"),
        ("audio", "bounce"),
        ("sculpt", "plot-sketch"),
        ("docs", "export-pdf"),
    ] {
        let description = files.json(&[workspace, "describe", verb]);
        let help = String::from_utf8(files.bytes(&[workspace, "help"], None)).unwrap();
        assert!(help.contains(verb), "{help}");
        let syntax = description["syntax"].as_str().unwrap();
        assert!(
            syntax.starts_with(&format!("liris {workspace} {verb} ")),
            "{syntax}"
        );
    }

    files.json(&["canvas", "new", design, "--width", "48", "--height", "32"]);
    let design_commands = br##"[
        {"op":"create","id":"tile","kind":"rectangle","x":3,"y":4,
         "width":30,"height":24,"fill":"#000000"},
        {"op":"add_color","id":"ink","name":"Signal ink","value":"#28649c"},
        {"op":"add_color_mode","id":"night","name":"Night"},
        {"op":"set_color","id":"ink","mode":"night","value":"#be5a32"},
        {"op":"bind_color","id":"tile","field":"fill","token":"ink"},
        {"op":"use_color_mode","id":"night"}
    ]"##;
    let batch: Value = serde_json::from_slice(&files.bytes(
        &["canvas", "apply", design, "-", "--if-revision", "0"],
        Some(design_commands),
    ))
    .unwrap();
    assert_eq!(batch["revision"], 1);
    let font = synthetic_font::synthetic_ttf();
    let font_id = format!("{:x}", Sha256::digest(&font));
    files.write("signal.ttf", &font);
    files.json(&[
        "canvas",
        "add-text",
        design,
        "caption",
        "--text",
        "AB",
        "--font-file",
        "signal.ttf",
        "--x",
        "7",
        "--y",
        "7",
        "--size",
        "20",
        "--fill",
        "#194673",
        "--if-revision",
        "1",
    ]);

    fs::remove_file(files.0.join("signal.ttf")).unwrap();
    let committed = files.read(design);
    let typography = files.json(&["draw", "inspect", design, "caption", "--if-revision", "2"]);
    assert_eq!(typography["typography"]["font"], font_id);
    assert_eq!(typography["typography"]["text"], "AB");
    assert_eq!(typography["typography"]["family"], "Liris Fixture");
    let original = files.bytes(
        &[
            "canvas",
            "render",
            design,
            "-",
            "--scale",
            "2",
            "--if-revision",
            "2",
        ],
        None,
    );
    let portable = files.bytes(
        &["canvas", "export", design, "-", "--if-revision", "2"],
        None,
    );
    let xml = roxmltree::Document::parse(std::str::from_utf8(&portable).unwrap()).unwrap();
    let svg = xml.root_element();
    assert_eq!(svg.attribute("viewBox"), Some("0 0 48 32"));
    assert!(
        svg.descendants()
            .any(|node| node.attribute("fill") == Some("#be5a32"))
    );
    assert!(
        svg.descendants()
            .any(|node| node.has_tag_name("path") && node.attribute("fill") == Some("#194673"))
    );
    assert!(!svg.descendants().any(|node| node.has_tag_name("text")));

    files.bytes(&["draw", "import", "vector.json", "-"], Some(&portable));
    files.bytes(
        &["video", "import", "edit.json", "-", "--format", "svg"],
        Some(&portable),
    );
    let drawn = files.bytes(
        &[
            "draw",
            "render",
            "vector.json",
            "-",
            "--scale",
            "2",
            "--if-revision",
            "0",
        ],
        None,
    );
    let video = files.bytes(
        &[
            "video",
            "render",
            "edit.json",
            "-",
            "--scale",
            "2",
            "--if-revision",
            "0",
        ],
        None,
    );
    files.bytes(
        &["photo", "import", "raster.json", "-", "--format", "png"],
        Some(&drawn),
    );
    let photographed = files.bytes(
        &["photo", "render", "raster.json", "-", "--if-revision", "0"],
        None,
    );
    let (width, height, expected) = rgba(&original);
    assert_eq!((width, height), (96, 64));
    for output in [&drawn, &video, &photographed] {
        let (output_width, output_height, pixels) = rgba(output);
        assert_eq!((output_width, output_height), (width, height));
        assert_eq!(pixels, expected);
    }
    let pixel = |x, y| {
        let offset = ((y * width + x) * 4) as usize;
        &expected[offset..offset + 4]
    };
    assert_eq!(pixel(0, 0), [0, 0, 0, 0]);
    assert_eq!(pixel(8, 10), [190, 90, 50, 255]);
    assert_eq!(pixel(17, 32), [25, 70, 115, 255]);

    files.reject(
        &[
            "draw",
            "set-text",
            design,
            "caption",
            "--text",
            "BA",
            "--if-revision",
            "1",
        ],
        "revision",
    );
    files.reject(
        &[
            "photo",
            "render",
            "raster.json",
            "stale.png",
            "--if-revision",
            "2",
        ],
        "revision",
    );
    assert!(!files.0.join("stale.png").exists());
    assert_eq!(files.read(design), committed);
    files.json(&[
        "draw",
        "set-text",
        design,
        "caption",
        "--text",
        "BA",
        "--if-revision",
        "2",
    ]);
    let edited = files.json(&["canvas", "inspect", design, "caption", "--if-revision", "3"]);
    assert_eq!(edited["typography"]["font"], font_id);
    assert_eq!(edited["typography"]["text"], "BA");
    files.json(&["canvas", "undo", design, "--if-revision", "3"]);
    let restored = files.bytes(
        &[
            "draw",
            "render",
            design,
            "-",
            "--scale",
            "2",
            "--if-revision",
            "4",
        ],
        None,
    );
    assert_eq!(rgba(&restored), (width, height, expected));
}

#[test]
fn sculpt_print_scale_and_color_survive_docs_pdf_review_and_reopen() {
    let files = Exchange::new();
    let sketch = "rule.json";
    files.json(&["sculpt", "new-sketch", sketch, "--unit", "in"]);
    let line = r#"[{"op":"edit_sketch","edit":{"action":"add_entity","id":"rule",
        "layer":"drawing","geometry":{"kind":"line","from":[0,0],"to":[2.5,1.25]}}}]"#;
    files.json(&["sculpt", "apply", sketch, line, "--if-revision", "0"]);
    files.json(&[
        "sculpt",
        "set-sketch-plot",
        sketch,
        "--spec",
        r#"{"paper":"a4","landscape":true,"scale":2,"title":"Inch control"}"#,
        "--if-revision",
        "1",
    ]);
    let design = files.read(sketch);
    let plan = files.json(&["sculpt", "read-sketch-plot", sketch, "--if-revision", "2"]);
    assert_eq!(plan["paper_mm"], json!([297.0, 210.0]));
    assert_eq!(plan["sheet"]["scale"], 2.0);
    let svg = files.bytes(
        &[
            "sculpt",
            "plot-sketch",
            sketch,
            "-",
            "--format",
            "svg",
            "--if-revision",
            "2",
        ],
        None,
    );
    let xml = roxmltree::Document::parse(std::str::from_utf8(&svg).unwrap()).unwrap();
    let page = xml.root_element();
    assert_eq!(page.attribute("width"), Some("297mm"));
    assert_eq!(page.attribute("height"), Some("210mm"));
    let rule = page
        .descendants()
        .find(|node| node.has_tag_name("line"))
        .unwrap();
    let coordinate = |name| rule.attribute(name).unwrap().parse::<f64>().unwrap();
    assert_eq!(coordinate("x2") - coordinate("x1"), 31.75);
    assert_eq!(coordinate("y1") - coordinate("y2"), 15.875);

    files.json(&[
        "sculpt",
        "plot-sketch",
        sketch,
        "sheet.png",
        "--if-revision",
        "2",
    ]);
    let plot = files.read("sheet.png");
    let png = png::Decoder::new(Cursor::new(&plot)).read_info().unwrap();
    assert_eq!((png.info().width, png.info().height), (3508, 2480));
    let density = png.info().pixel_dims.unwrap();
    assert_eq!(
        (density.xppu, density.yppu, density.unit),
        (11_811, 11_811, png::Unit::Meter)
    );

    files.json(&["photo", "import", "photo.json", "sheet.png"]);
    let photo = files.json(&[
        "photo",
        "read-dimensions",
        "photo.json",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        photo["density"],
        json!({"x_ppu":11811,"y_ppu":11811,"unit":"meter"})
    );
    let physical = photo["print_mm"].as_array().unwrap();
    assert!((physical[0].as_f64().unwrap() - 297.0).abs() < 0.05);
    assert!((physical[1].as_f64().unwrap() - 210.0).abs() < 0.05);
    files.json(&[
        "photo",
        "adjust",
        "photo.json",
        "image-1",
        "--invert",
        "--if-revision",
        "0",
    ]);
    files.json(&[
        "photo",
        "render",
        "photo.json",
        "photo-a4.png",
        "--if-revision",
        "1",
    ]);
    let photo_png = files.read("photo-a4.png");
    let rendered = png::Decoder::new(Cursor::new(&photo_png))
        .read_info()
        .unwrap();
    assert_eq!(
        (rendered.info().width, rendered.info().height),
        (3508, 2480)
    );
    let rendered_density = rendered.info().pixel_dims.unwrap();
    assert_eq!(
        (
            rendered_density.xppu,
            rendered_density.yppu,
            rendered_density.unit
        ),
        (density.xppu, density.yppu, density.unit)
    );
    assert_ne!(photo_png, plot);
    files.json(&["photo", "import", "photo-reopen.json", "photo-a4.png"]);
    let reopened = files.json(&[
        "photo",
        "read-dimensions",
        "photo-reopen.json",
        "--if-revision",
        "0",
    ]);
    assert_eq!(reopened["print_mm"], photo["print_mm"]);
    assert_eq!(files.read("sheet.png"), plot);

    files.reject(
        &[
            "sculpt",
            "plot-sketch",
            sketch,
            "stale.pdf",
            "--if-revision",
            "1",
        ],
        "revision",
    );
    assert!(!files.0.join("stale.pdf").exists());
    files.json(&[
        "sculpt",
        "plot-sketch",
        sketch,
        "sheet.pdf",
        "--if-revision",
        "2",
    ]);
    let pdf = files.read("sheet.pdf");
    files.json(&["docs", "import-pdf", "review.json", "sheet.pdf"]);
    let read = files.json(&["docs", "read-pdf", "review.json", "--if-revision", "0"]);
    let page = &read["pages"][0];
    let id = page["id"].as_str().unwrap();
    assert_eq!(read["unit"], "pt");
    let points_to_mm = |extent: &Value| extent.as_f64().unwrap() * 25.4 / 72.0;
    assert!((points_to_mm(&page["width"]) - 297.0).abs() < 1e-6);
    assert!((points_to_mm(&page["height"]) - 210.0).abs() < 1e-6);

    let preview = files.bytes(
        &[
            "docs",
            "preview-pdf-page",
            "review.json",
            "-",
            "--page",
            id,
            "--if-revision",
            "0",
        ],
        None,
    );
    let xml = roxmltree::Document::parse(std::str::from_utf8(&preview).unwrap()).unwrap();
    let path = xml
        .descendants()
        .find(|node| node.attribute("stroke") == Some("#345477"))
        .unwrap();
    let numbers: Vec<f64> = path
        .attribute("d")
        .unwrap()
        .split(['M', 'L', ',', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap())
        .collect();
    assert_eq!(numbers.len(), 4);
    assert!((numbers[2] - numbers[0] - 90.0).abs() < 1e-6);
    assert!((numbers[3] - numbers[1] - 45.0).abs() < 1e-6);
    files.json(&[
        "docs",
        "set-pdf-annotation",
        "review.json",
        "reviewed",
        "--page",
        id,
        "--kind",
        "note",
        "--bounds",
        "40,40,55,55",
        "--text",
        "Scale confirmed",
        "--if-revision",
        "0",
    ]);
    files.json(&[
        "docs",
        "export-pdf",
        "review.json",
        "reviewed.pdf",
        "--if-revision",
        "1",
    ]);
    files.json(&["docs", "import-pdf", "reopened.json", "reviewed.pdf"]);
    let reopened = files.json(&["docs", "read-pdf", "reopened.json", "--if-revision", "0"]);
    assert_eq!(reopened["pages"][0]["media_box"], page["media_box"]);
    assert_eq!(
        reopened["pages"][0]["annotations"][0]["text"],
        "Scale confirmed"
    );
    assert_eq!(
        reopened["pages"][0]["annotations"][0]["bounds"],
        json!([40.0, 40.0, 55.0, 55.0])
    );
    let reopened_preview = files.bytes(
        &[
            "docs",
            "preview-pdf-page",
            "reopened.json",
            "-",
            "--page",
            reopened["pages"][0]["id"].as_str().unwrap(),
            "--if-revision",
            "0",
        ],
        None,
    );
    assert_eq!(reopened_preview, preview);
    assert_eq!(files.read("sheet.pdf"), pdf);
    assert_eq!(files.read(sketch), design);
}

fn pcm_broadcast_wave(samples: &[u8], source_clock: u64) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend(1_u16.to_le_bytes());
    fmt.extend(2_u16.to_le_bytes());
    fmt.extend(48_000_u32.to_le_bytes());
    fmt.extend(192_000_u32.to_le_bytes());
    fmt.extend(4_u16.to_le_bytes());
    fmt.extend(16_u16.to_le_bytes());
    let mut bext = [0; 602];
    bext[..11].copy_from_slice(b"Harbor test");
    bext[256..260].copy_from_slice(b"Unit");
    bext[338..346].copy_from_slice(&source_clock.to_le_bytes());
    bext[346..348].copy_from_slice(&2_u16.to_le_bytes());
    let mut riff = b"RIFF\0\0\0\0WAVE".to_vec();
    for (tag, data) in [
        (b"fmt ", fmt.as_slice()),
        (b"bext", &bext),
        (b"data", samples),
    ] {
        riff.extend(tag);
        riff.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        riff.extend(data);
    }
    let size = u32::try_from(riff.len() - 8).unwrap();
    riff[4..8].copy_from_slice(&size.to_le_bytes());
    riff
}

fn wave_chunk<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut remaining = &bytes[12..];
    while !remaining.is_empty() {
        let length = u32::from_le_bytes(remaining[4..8].try_into().unwrap()) as usize;
        if &remaining[..4] == tag {
            return Some(&remaining[8..8 + length]);
        }
        remaining = &remaining[8 + length + (length & 1)..];
    }
    None
}

#[test]
fn video_exact_ntsc_range_round_trips_to_audio_with_opt_in_bwf_clock() {
    let files = Exchange::new();
    let source_clock = 9_007_199_254_740_995_u64;
    let samples: Vec<u8> = (0..5000_i16)
        .flat_map(|index| {
            (index - 1700)
                .to_le_bytes()
                .into_iter()
                .chain((700 - index).to_le_bytes())
        })
        .collect();
    let source = pcm_broadcast_wave(&samples, source_clock);
    files.write("take.bwf", &source);
    let cut = "cut.json";
    files.json(&["video", "new", cut, "--width", "48", "--height", "32"]);
    let ntsc = (30_000.0_f64 / 1001.0).to_string();
    files.json(&[
        "video",
        "set-timeline",
        cut,
        "--fps",
        &ntsc,
        "--frames",
        "8",
        "--if-revision",
        "0",
    ]);
    files.json(&[
        "audio",
        "place",
        cut,
        "signal",
        "take.bwf",
        "--start",
        "1602",
        "--if-revision",
        "1",
    ]);
    let committed = files.read(cut);
    let clip = files.json(&["audio", "inspect", cut, "signal", "--if-revision", "2"]);
    assert_eq!(clip["bwf"]["time_reference"], source_clock.to_string());
    assert_eq!(clip["bwf"]["description"], "Harbor test");
    assert_eq!(clip["bwf"]["originator"], "Unit");
    let video = files.json(&["video", "lanes", cut, "--if-revision", "2"]);
    assert_eq!(video["sample_rate"], 48_000);
    assert_eq!(video["audio"][0]["sample_start"], 1602);
    assert_eq!(video["audio"][0]["sample_end"], 6602);

    // Video uses an inclusive frame range. Audio uses a half-open sample range.
    let first = (2 * 48_000 * 1001 / 30_000).to_string();
    let end = (4 * 48_000 * 1001 / 30_000).to_string();
    assert_eq!((&*first, &*end), ("3203", "6406"));
    let result = files.json(&[
        "video",
        "bounce",
        cut,
        "timed.wav",
        "--from",
        "2",
        "--to",
        "3",
        "--if-revision",
        "2",
    ]);
    assert_eq!(result["start"], 3203);
    assert_eq!(result["end"], 6406);
    let captured = files.bytes(
        &[
            "audio",
            "bounce",
            cut,
            "-",
            "--format",
            "bwf",
            "--start",
            &first,
            "--end",
            &end,
            "--bwf-from",
            "signal",
            "--if-revision",
            "2",
        ],
        None,
    );
    let film = files.read("timed.wav");
    assert_eq!(wave_chunk(&film, b"fmt "), wave_chunk(&source, b"fmt "));
    assert_eq!(
        wave_chunk(&film, b"data").unwrap(),
        &samples[1601 * 4..4804 * 4]
    );
    assert_eq!(wave_chunk(&captured, b"data"), wave_chunk(&film, b"data"));
    assert!(wave_chunk(&film, b"bext").is_none());
    let rebased_clock = source_clock + 1601;
    assert_eq!(
        &wave_chunk(&captured, b"bext").unwrap()[338..346],
        &rebased_clock.to_le_bytes()
    );

    files.write("timed.bwf", &captured);
    files.json(&[
        "audio",
        "import",
        "plain.json",
        "timed.wav",
        "--id",
        "return",
    ]);
    files.json(&[
        "audio",
        "import",
        "delivered.json",
        "timed.bwf",
        "--id",
        "return",
    ]);
    let plain = files.json(&[
        "audio",
        "inspect",
        "plain.json",
        "return",
        "--if-revision",
        "0",
    ]);
    assert!(plain["bwf"].is_null());
    let delivered = files.json(&[
        "audio",
        "inspect",
        "delivered.json",
        "return",
        "--if-revision",
        "0",
    ]);
    assert_eq!(delivered["length"], 3203);
    assert_eq!(
        delivered["bwf"]["time_reference"],
        rebased_clock.to_string()
    );
    assert_eq!(delivered["bwf"]["description"], "Harbor test");
    assert_eq!(delivered["bwf"]["originator"], "Unit");
    let round_trip = files.bytes(
        &[
            "audio",
            "bounce",
            "delivered.json",
            "-",
            "--format",
            "bwf",
            "--bwf-from",
            "return",
            "--if-revision",
            "0",
        ],
        None,
    );
    assert_eq!(wave_chunk(&round_trip, b"data"), wave_chunk(&film, b"data"));
    assert_eq!(
        wave_chunk(&round_trip, b"bext"),
        wave_chunk(&captured, b"bext")
    );

    files.reject(
        &["audio", "bounce", cut, "timed.wav", "--if-revision", "2"],
        "timed.wav already exists. Add --overwrite true",
    );
    files.reject(
        &["video", "bounce", cut, "stale.wav", "--if-revision", "1"],
        "revision",
    );
    assert!(!files.0.join("stale.wav").exists());
    assert_eq!(files.read("timed.wav"), film);
    assert_eq!(files.read(cut), committed);
    assert_eq!(files.read("take.bwf"), source);
}
