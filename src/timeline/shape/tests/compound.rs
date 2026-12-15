use super::*;

const OUTER: &str = "M0 0 L72 0 L72 60 L0 60 Z";
const HOLE: &str = "M12 12 L12 42 L44 42 L44 12 Z";
const ISLAND: &str = "M21 22 L31 22 L31 32 L21 32 Z";
const LOOSE: &str = "M90 5 L106 5 L106 21 L90 21 Z";
const END_OUTER: &str = "M80 72 L80 12 L8 12 L8 72 Z";
const END_HOLE: &str = "M56 18 L56 48 L24 48 L24 18 Z";
const END_ISLAND: &str = "M30 28 L30 38 L40 38 L40 28 Z";
const END_LOOSE: &str = "M89 28 L89 44 L105 44 L105 28 Z";

fn path_key(frame: u32, path: &str) -> Value {
    let mut change = key(frame, "path", 112.0, 76.0, "#c43f2b");
    change["shape"]["d"] = json!(path);
    change
}

fn artwork(a: &str, b: &str) -> crate::Document {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"set","id":"art","stroke":"none"}),
        path_key(0, a),
        path_key(8, b),
    ])
    .unwrap();
    doc
}

fn png(doc: &crate::Document, frame: u32) -> Vec<u8> {
    doc.at_frame(frame)
        .unwrap()
        .render_png(None, 1, None)
        .unwrap()
}

fn coverage(doc: &crate::Document, frame: u32, in_local_coordinates: &[(u32, u32)]) -> Vec<u8> {
    let pixmap = resvg::tiny_skia::Pixmap::decode_png(&png(doc, frame)).unwrap();
    in_local_coordinates
        .iter()
        .map(|&(x, y)| pixmap.pixel(x + 12, y + 16).unwrap().alpha())
        .collect()
}

#[test]
fn nested_holes_and_disconnected_paths_keep_their_winding_and_geometric_assignment() {
    let start = [ISLAND, OUTER, LOOSE, HOLE].join(" ");
    let end = [END_LOOSE, END_OUTER, END_HOLE, END_ISLAND].join(" ");
    let mut doc = artwork(&start, &end);
    let reordered = artwork(
        &[OUTER, HOLE, ISLAND, LOOSE].join(" "),
        &[END_ISLAND, END_HOLE, END_OUTER, END_LOOSE].join(" "),
    );
    assert_eq!(layer(&doc, 0)["d"], start);
    assert_eq!(layer(&doc, 8)["d"], end);
    assert_eq!(
        layer(&doc, 4)["shape_segments"][0]["contours"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    // Sample solid outer, hole, island inside hole, loose island and the gap.
    assert_eq!(
        coverage(&doc, 4, &[(10, 10), (19, 20), (27, 29), (95, 22), (82, 22)]),
        [255, 0, 255, 255, 0]
    );
    let stored = serde_json::to_vec(&doc).unwrap();
    let replayed: crate::Document = serde_json::from_slice(&stored).unwrap();
    for frame in 0..9 {
        let expected = png(&doc, frame);
        assert_eq!(png(&doc, frame), expected);
        assert_eq!(png(&replayed, frame), expected);
        assert_eq!(png(&reordered, frame), expected);
    }
    let apng = doc.render_apng(Default::default(), 0).unwrap();
    assert_eq!(replayed.render_apng(Default::default(), 0).unwrap(), apng);
    assert_eq!(
        png::Decoder::new(Cursor::new(apng))
            .read_info()
            .unwrap()
            .info()
            .animation_control
            .unwrap()
            .num_frames,
        9
    );
    assert_eq!(
        doc.render_gif(Default::default(), 0).unwrap(),
        replayed.render_gif(Default::default(), 0).unwrap()
    );
    doc.edit(&[json!({"op":"set_key","id":"art","frame":0,"easing":{"shape":"hold"}})])
        .unwrap();
    assert_eq!(layer(&doc, 4)["d"], start);
}

#[test]
fn equal_area_contours_use_authored_order_to_move_between_disconnected_positions() {
    let left = "M4 4 L28 4 L28 40 L4 40 Z";
    let right = "M50 6 L74 6 L74 42 L50 42 Z";
    let start = [left, right].join(" ");
    let swapped = [right, left].join(" ");
    let doc = artwork(&start, &swapped);
    let positions = [(10, 12), (36, 20), (60, 16)];
    assert_eq!(coverage(&doc, 0, &positions), [255, 0, 255]);
    assert_eq!(coverage(&doc, 4, &positions), [0, 255, 0]);
    assert_eq!(coverage(&doc, 8, &positions), [255, 0, 255]);
}

#[test]
fn unmatched_holes_and_islands_collapse_in_place_and_merge_symmetrically() {
    let solid = "M0 0 L96 0 L96 60 L0 60 Z";
    let perforated = [solid, "M24 15 L24 45 L72 45 L72 15 Z"].join(" ");
    let hole = artwork(solid, &perforated);
    let remove = artwork(&perforated, solid);
    let segment = &layer(&hole, 4)["shape_segments"][0]["contours"][1];
    assert_eq!(segment["a"][0], 43.2);
    assert_eq!(segment["a"][1], 27.0);
    let ring_points = [(48, 30), (30, 30), (24, 28), (72, 28)];
    assert_eq!(coverage(&hole, 0, &ring_points), [255, 255, 255, 255]);
    assert_eq!(coverage(&hole, 4, &ring_points), [0, 255, 255, 255]);
    assert_eq!(png(&hole, 4), png(&remove, 4));
    assert_eq!(coverage(&hole, 8, &ring_points), [0, 0, 0, 255]);
    let split = "M0 0 L42 0 L42 60 L0 60 Z M62 0 L96 0 L96 60 L62 60 Z";
    let divide = artwork(solid, split);
    let merge = artwork(split, solid);
    let island_points = [(30, 30), (70, 6), (79, 6), (79, 30), (93, 30)];
    assert_eq!(coverage(&divide, 4, &island_points), [255, 0, 0, 255, 0]);
    assert_eq!(png(&divide, 4), png(&merge, 4));
    assert_eq!(layer(&divide, 0)["d"], solid);
    assert_eq!(layer(&divide, 8)["d"], split);
}

#[test]
fn compound_shape_validation_is_atomic_and_bounds_the_geometry() {
    let mut doc = artwork(OUTER, &[OUTER, HOLE].join(" "));
    let baseline = serde_json::to_vec(&doc).unwrap();
    let octagon = "M0 2 L2 0 L6 0 L8 2 L8 6 L6 8 L2 8 L0 6 Z";
    let full = [octagon; MAX_CONTOURS].join(" ");
    let exact_budget = path_key(8, &full);
    assert_eq!(
        serde_json::from_value::<ShapeKey>(exact_budget["shape"].clone())
            .unwrap()
            .cost(),
        MAX_SEGMENTS
    );
    for (path, expected) in [
        (format!("{OUTER} M12 12 L24 24"), "closed contours"),
        (format!("{OUTER} M12 12 Z"), "nonempty"),
        (format!("{OUTER} L31 42 Z"), "closed contours"),
        (
            format!("{OUTER} M12 12 L0 0 M13 13 L2 2 Z"),
            "closed contours",
        ),
        (
            format!("{OUTER} M4294967296 0 L0 0 Z"),
            "local geometry limit",
        ),
        ([OUTER; MAX_CONTOURS + 1].join(" "), "16 contours"),
        (full.replacen("L2 0", "L1 1 L2 0", 1), "128 segments"),
        (format!("{OUTER}{}", " ".repeat(MAX_PATH_BYTES)), "bytes"),
    ] {
        let error = doc.edit(&[path_key(8, &path)]).unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert_eq!(serde_json::to_vec(&doc).unwrap(), baseline);
    }
    let error = doc
        .edit(&[json!({"op":"add_hint","id":"art","frame":0})])
        .unwrap_err();
    assert!(error.contains("single-contour"));
    assert_eq!(serde_json::to_vec(&doc).unwrap(), baseline);
    let mut stored: Value = serde_json::from_slice(&baseline).unwrap();
    stored["layers"][0]["keyframes"][0]["hints"] = json!([{}]);
    let error = serde_json::from_value::<crate::Document>(stored).unwrap_err();
    assert!(error.to_string().contains("single-contour"));
    let mut stored: Value = serde_json::from_slice(&baseline).unwrap();
    stored["layers"][0]["fill_rule"] = json!("evenodd");
    let error = serde_json::from_value::<crate::Document>(stored).unwrap_err();
    assert!(error.to_string().contains("nonzero"));
    doc.edit(&[exact_budget]).unwrap();
    assert_eq!(layer(&doc, 8)["d"], full);
    assert_eq!(
        layer(&doc, 4)["shape_segments"][0]["contours"]
            .as_array()
            .unwrap()
            .len(),
        16
    );
}

#[test]
fn editable_lottie_refuses_compound_shape_samples_and_frames_mode_works() {
    let doc = artwork(OUTER, &[OUTER, HOLE].join(" "));
    let error = doc
        .render_lottie(Default::default(), crate::LottieMode::Vector)
        .unwrap_err();
    assert!(error.contains("compound shape tween geometry"));
    assert!(error.contains("use frames mode"));
    let bytes = doc
        .render_lottie(Default::default(), crate::LottieMode::Frames)
        .unwrap();
    let output: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(output["assets"].as_array().unwrap().iter().any(|asset| {
        asset["p"]
            .as_str()
            .is_some_and(|url| url.starts_with("data:image/png;base64,"))
    }));
}
