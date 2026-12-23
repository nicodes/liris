use kurbo::{ParamCurve, ParamCurveArclen, Point, Shape as _};
use serde_json::{Value, json};

use super::{points::PointPath, *};

fn points(text: &str) -> PointPath {
    PointPath::try_from(text.to_owned()).unwrap()
}

fn line(id: &str, points: &str) -> Value {
    json!({"op":"create","kind":"path","id":id,"points":points,"fill":"none","stroke":"#123"})
}

fn drawing(changes: &[Value]) -> Document {
    let mut document = Document::new(200, 200).unwrap();
    document.edit(changes).unwrap();
    document
}

#[test]
fn written_points_keep_their_form_and_explain_mistakes() {
    for text in [
        "0,0@0 40.5,-20* 80,0*@1.5",
        "0,0 9,0 9,9 z 3,3* 6,3* 6,6* z",
        "0,0 9,9 ; 1,0 9,8",
    ] {
        assert_eq!(points(text).to_string(), text);
    }
    assert_eq!(points("0,0*@2 5,5@1* 0,0z").to_string(), "0,0*@2 5,5*@1 z");
    for (text, part) in [
        ("", "at least two points"),
        ("4,4", "two different points"),
        ("4,4 4,4 8,8", "two times in a row"),
        ("0,0 40;20", "write x,y"),
        ("0,0 40", "point 2 is \"40\""),
        ("0,0 9,9@-1", "from 0 to 10000"),
        ("0,0 nan,9", "coordinates must be numbers"),
    ] {
        let error = PointPath::try_from(text.to_owned()).unwrap_err();
        assert!(error.contains(part), "{text:?}: {error}");
    }
}

#[test]
fn four_points_make_a_round_circle_and_corners_stay_sharp() {
    let circle = points("50,10 90,50 50,90 10,50 z").path();
    for segment in circle.segments() {
        for step in 0..=8 {
            let radius = segment
                .eval(f64::from(step) / 8.0)
                .distance(Point::new(50.0, 50.0));
            assert!((radius - 40.0).abs() < 0.05, "radius {radius}");
        }
    }
    assert_eq!(
        points("0,0* 40,0* 40,30* z").data(),
        "M0 0 L40 0 L40 30 L0 0 Z"
    );
    // The run that crosses the first point keeps the order of the commands.
    let wrapped = points("0,0 40,0* 40,30* 0,30 z");
    let ends: Vec<_> = wrapped
        .path()
        .segments()
        .map(|segment| segment.end())
        .collect();
    assert_eq!(
        ends,
        [(40.0, 0.0), (40.0, 30.0), (0.0, 30.0), (0.0, 0.0)].map(Point::from)
    );
}

#[test]
fn a_line_that_turns_back_bends_tightly_and_does_not_become_a_loop() {
    let bounds = points("0,0 10,100 20,0 30,100").path().bounding_box();
    assert!(bounds.x0 > -20.0 && bounds.x1 < 50.0, "{bounds:?}");
    assert!(bounds.y0 > -10.0 && bounds.y1 < 110.0, "{bounds:?}");
}

#[test]
fn outlines_have_the_written_width_and_no_holes_in_tight_bends() {
    let document = drawing(&[
        line(
            "hairpin",
            "20,20@0 60,150@30 100,20@30 110,20@30 140,160@8 180,30@0",
        ),
        json!({"op":"create","kind":"path","id":"even","points":"10,100 100,100 190,100","fill":"none",
            "stroke":"#123","stroke_width":20,"stroke_style":{"profile":[[0,0],[0.5,1],[1,0]]}}),
    ]);
    let hairpin = &document.layers[0];
    let outline = hairpin.ink_outline().unwrap();
    let path = hairpin.geometry_path();
    let total: f64 = path.segments().map(|segment| segment.arclen(1e-6)).sum();
    assert!(outline.elements().len() < 400);
    assert!(total > 400.0);
    for segment in path.segments().skip(1).take(3) {
        for step in 0..=40 {
            // Every place near the centerline is painted, also inside the bends.
            let center = segment.eval(f64::from(step) / 40.0);
            for (x, y) in [(0.0, 0.0), (3.0, 0.0), (0.0, 3.0), (-3.0, 0.0), (0.0, -3.0)] {
                assert!(outline.winding(center + (x, y)) > 0, "a hole at {center:?}");
            }
        }
    }
    let even = document.layers[1].ink_outline().unwrap();
    let middle = [
        (100.0, 90.3, 1),
        (100.0, 109.7, 1),
        (100.0, 89.7, 0),
        (100.0, 110.3, 0),
        (11.0, 102.0, 0),
    ];
    for (x, y, winding) in middle {
        assert_eq!(even.winding(Point::new(x, y)), winding, "{x},{y}");
    }
    assert!(
        (even.bounding_box().width() - 180.0).abs() < 1e-6,
        "sharp ends"
    );
}

#[test]
fn a_moved_point_stays_smooth_and_an_edited_path_keeps_its_widths() {
    let mut document = drawing(&[
        line("a", "10,10@0 50,40@6 90,10@0"),
        line("b", "0,0 9,9 20,0"),
    ]);
    document
        .edit(&[json!({"op":"move_point","id":"a","segment":1,"x":60,"y":50})])
        .unwrap();
    let state = document.inspect();
    assert_eq!(state["layers"][0]["points"], "10,10@0 60,50@6 90,10@0");
    assert_eq!(document.points("a").unwrap()[1]["width"], 6.0);
    let saved = serde_json::to_value(&document).unwrap();
    let mut reopened: Document = serde_json::from_value(saved.clone()).unwrap();
    reopened.edit(&[json!({"op":"select","id":"b"})]).unwrap();
    assert_eq!(reopened.inspect()["layers"][0], state["layers"][0]);

    document
        .edit(&[json!({"op":"move_point","id":"a","segment":1,"point":0,"x":30,"y":60})])
        .unwrap();
    let edited = &document.inspect()["layers"][0];
    assert!(edited.get("points").is_none());
    let stops = edited["stroke_style"]["profile"].as_array().unwrap();
    assert_eq!((stops.len(), &stops[1][1]), (3, &json!(6.0)));
}

#[test]
fn a_path_needs_only_an_id_and_its_points() {
    let mut document = drawing(&[
        json!({"op":"create","kind":"path","id":"wave","d":"m10 10h20v20a10 10 0 0 1-10 10z","blend":"multiply"}),
    ]);
    let layer = &document.inspect()["layers"][0];
    assert_eq!((&layer["width"], &layer["x"]), (&json!(200.0), &json!(0.0)));
    assert_eq!(layer["blend"], "multiply");
    assert!(
        layer["d"]
            .as_str()
            .unwrap()
            .starts_with("M 10 10 L 30 10 L 30 30 C")
    );
    let error = document
        .edit(&[json!({"op":"create","kind":"rectangle","id":"box","x":0,"y":0,"width":5})])
        .unwrap_err();
    assert!(error.contains("needs height"), "{error}");
    for style in [
        json!({"profile":"thin"}),
        json!({"profile":[[0,1]]}),
        json!({"profile":[[0.5,1],[0.5,0]]}),
        json!({"profile":"taper","dashes":[4,4]}),
        json!({"pressure":0.2,"scaling":"fixed"}),
        json!({"light":{"from":[0,0],"amount":0.3}}),
    ] {
        let edit = json!({"op":"set","id":"wave","stroke_style":style});
        assert!(document.edit(&[edit]).is_err());
    }
}

#[test]
fn light_makes_the_near_side_of_an_outline_thinner() {
    let style = json!({"light":{"from":[-1,0],"amount":0.5}});
    let document = drawing(&[
        json!({"op":"create","kind":"rectangle","id":"box","x":50,"y":50,"width":100,"height":100,
            "stroke":"#123","stroke_width":10,"stroke_style":style}),
        json!({"op":"create","kind":"path","id":"turned","d":"M50 50 L50 150 L150 150 L150 50 Z",
            "stroke":"#123","stroke_width":10,"stroke_style":style}),
    ]);
    for layer in &document.layers {
        let outline = layer.ink_outline().unwrap();
        let painted = |x: f64| outline.winding(Point::new(x, 100.0)) != 0;
        assert!(painted(48.0) && !painted(46.5), "{}: lit side", layer.id);
        assert!(painted(156.5) && !painted(158.5), "{}: far side", layer.id);
    }
}

#[test]
fn ink_reaches_svg_outline_stroke_and_formats_without_it() {
    let mut document = drawing(&[
        json!({"op":"create","kind":"ellipse","id":"leaf","x":20,"y":20,"width":100,"height":60,"fill":"#8a4",
            "stroke":"#123","stroke_width":8,"opacity":0.5,"stroke_style":{"pressure":0.3}}),
        line("vein", "30,50@0 70,46@5 110,50@0"),
        json!({"op":"group","id":"plant","members":["leaf","vein"]}),
    ]);
    let svg = document.svg().unwrap();
    assert!(!svg.contains("stroke-width"), "{svg}");
    assert_eq!(svg.matches("fill=\"#123\"").count(), 2);
    let plain = document.project_ink().unwrap();
    plain.validate().unwrap();
    assert_eq!(
        plain.inspect()["groups"][0]["members"],
        json!(["leaf-drawn", "vein"])
    );
    assert_eq!(
        plain.render_png(None, 1, None).unwrap(),
        document.render_png(None, 1, None).unwrap()
    );
    assert!(document.export_vector_pdf(None, false).is_ok());

    document
        .edit(&[json!({"op":"outline_stroke","id":"vein"})])
        .unwrap();
    let vein = &document.inspect()["layers"][1];
    assert_eq!(
        (&vein["fill"], &vein["stroke"]),
        (&json!("#123"), &json!("none"))
    );
    assert!(vein.get("points").is_none());
}

#[test]
fn a_closed_ink_line_reaches_sketch_as_one_contour() {
    let document = drawing(&[
        json!({"op":"create","kind":"path","id":"disc","points":"60,20 100,60 60,100 20,60 z","fill":"#8a4",
            "stroke":"#123","stroke_width":8,"stroke_style":{"light":{"from":[-1,-1],"amount":0.4}}}),
    ]);
    let (bytes, report) = document.export_sketch_design(true).unwrap();
    assert!(
        !report.warnings.iter().any(|line| line.contains("contour")),
        "{:?}",
        report.warnings
    );
    let copy = crate::PreparedSketchDesign::read(&bytes)
        .unwrap()
        .into_document(true)
        .unwrap();
    let copy = copy.render_png(None, 1, None).unwrap();
    let pixel = |png: &[u8], x: usize, y: usize| {
        let (width, _, samples) = crate::raster::decode_rgba(png, false).unwrap();
        let at = (y * width as usize + x) * 4;
        samples[at..at + 4].to_vec()
    };
    let original = document.render_png(None, 1, None).unwrap();
    for (x, y) in [(60, 60), (20, 60), (100, 60), (60, 100), (150, 150)] {
        assert_eq!(pixel(&copy, x, y), pixel(&original, x, y), "{x},{y}");
    }
}

#[test]
fn an_edge_follows_the_lit_part_of_the_outline() {
    let style = json!({"edge":{"color":"#ff8800","width":6,"from":[-1,0],"offset":4}});
    let mut document = drawing(&[
        json!({"op":"create","kind":"rectangle","id":"box","x":50,"y":50,"width":100,"height":100,
            "fill":"#445566","stroke":"#112233","stroke_width":10,"stroke_style":style}),
        json!({"op":"create","kind":"path","id":"turned","d":"M50 50 L50 150 L150 150 L150 50 Z",
            "stroke":"#112233","stroke_width":10,"stroke_style":style}),
    ]);
    for layer in &document.layers {
        let (color, edge) = layer.edge_outline().unwrap().unwrap();
        assert_eq!(color, "#ff8800");
        let painted = |x: f64, y: f64| edge.winding(Point::new(x, y)) != 0;
        // The middle is 4 pixels outside of the outline, and 6 pixels wide.
        assert!(painted(44.0, 100.0) && painted(48.0, 100.0), "{}", layer.id);
        assert!(!painted(42.0, 100.0) && !painted(50.0, 100.0));
        for (x, y) in [
            (154.0, 100.0),
            (100.0, 46.0),
            (100.0, 154.0),
            (100.0, 100.0),
        ] {
            assert!(!painted(x, y), "{}: {x},{y}", layer.id);
        }
        let bounds = layer.ink_bounds(Matrix::IDENTITY).unwrap();
        assert!((42.5..43.5).contains(&bounds.x0), "{bounds:?}");
    }

    // The edge moves with the shape, and formats without it get a filled path.
    let plain = document.project_ink().unwrap();
    plain.validate().unwrap();
    assert_eq!(
        plain.inspect()["groups"][0]["members"],
        json!(["box", "box-ink", "box-edge"])
    );
    assert_eq!(
        plain.render_png(None, 1, None).unwrap(),
        document.render_png(None, 1, None).unwrap()
    );
    assert!(document.ink_outlines().unwrap()["box"]["edge"].is_string());
    document
        .edit(&[json!({"op":"move","id":"box","x":80,"y":50})])
        .unwrap();
    let (_, edge) = document.layers[0].edge_outline().unwrap().unwrap();
    assert!(edge.winding(Point::new(76.0, 100.0)) != 0);

    let set = |style| json!({"op":"set","id":"box","stroke_style":style});
    // An edge takes the direction of the light.
    document
        .edit(&[set(
            json!({"light":{"from":[1,0],"amount":0.4},"edge":{"color":"#fff","width":4}}),
        )])
        .unwrap();
    let (_, edge) = document.layers[0].edge_outline().unwrap().unwrap();
    assert!(edge.winding(Point::new(180.0, 100.0)) != 0);
    for style in [
        json!({"edge":{"color":"#fff","width":4}}),
        json!({"edge":{"color":"white","width":4,"from":[1,0]}}),
        json!({"edge":{"color":"#fff","width":0,"from":[1,0]}}),
        json!({"edge":{"color":"#fff","width":4,"from":[0,0]}}),
        json!({"edge":{"color":"#fff","width":4,"from":[1,0]},"dashes":[4,4]}),
    ] {
        assert!(document.edit(&[set(style)]).is_err());
    }
}
