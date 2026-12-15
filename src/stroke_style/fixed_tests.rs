use std::io::Cursor;

use serde_json::{Value, json};

use super::*;

fn rectangle(id: &str, x: f64, y: f64, w: f64, h: f64) -> Value {
    json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":w,"height":h,"fill":"none"})
}

fn stroke(id: &str, width: u32, style: Value) -> Value {
    json!({"op":"set","id":id,"stroke":"#123","stroke_width":width,"stroke_style":style})
}

struct Image {
    width: usize,
    pixels: Vec<u8>,
}

impl Image {
    fn render(doc: &Document, scale: u32) -> Self {
        let png = doc.render_png(None, scale, None).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        Self {
            width: info.width as usize,
            pixels,
        }
    }
    fn pixel(&self, x: usize, y: usize) -> &[u8] {
        &self.pixels[(y * self.width + x) * 4..][..4]
    }
    fn alpha(&self, x: usize, y: usize) -> u8 {
        self.pixel(x, y)[3]
    }
}

#[test]
fn nested_mirrored_animation_keeps_width_and_export_scale() {
    let mut doc = Document::new(120, 80).unwrap();
    doc.edit(&[
        rectangle("mark", 8.0, 12.0, 20.0, 16.0),
        stroke("mark", 4, json!({"scaling":"fixed"})),
        rectangle("dummy", 0.0, 0.0, 1.0, 1.0),
        json!({"op":"group","id":"inner","members":["mark","dummy"]}),
        json!({"op":"transform","id":"inner","matrix":[1.5,0,0,2,2,6]}),
        rectangle("outer-dummy", 0.0, 0.0, 1.0, 1.0),
        json!({"op":"group","id":"outer","members":["inner","outer-dummy"]}),
        json!({"op":"transform","id":"outer","matrix":[-1,0,0,0.5,96,4]}),
        json!({"op":"set_timeline","fps":12,"frames":4}),
        json!({"op":"set_key","id":"mark","frame":1,"scale_x":2,"scale_y":0.5}),
        json!({"op":"set_key","id":"mark","frame":2,"scale_x":0}),
    ])
    .unwrap();
    assert!(
        doc.svg()
            .unwrap()
            .contains("vector-effect=\"non-scaling-stroke\"")
    );
    let frame = doc.at_frame(1).unwrap();
    for scale in [1, 2] {
        let image = Image::render(&frame, scale as u32);
        assert!(
            (0..80 * scale)
                .filter(|&y| image.alpha(66 * scale, y) > 0)
                .count()
                == 8 * scale
        );
        assert!(
            (0..120 * scale)
                .filter(|&x| image.alpha(x, 27 * scale) > 0)
                .count()
                == 8 * scale
        );
    }
    assert!(
        Image::render(&doc.at_frame(2).unwrap(), 1)
            .pixels
            .iter()
            .all(|&value| value == 0)
    );
}

#[test]
fn fixed_dashes_and_caps_use_the_scaled_path_centerline_and_fit() {
    let mut doc = Document::new(160, 90).unwrap();
    doc.edit(&[
        json!({"op":"create","id":"dash","kind":"path","x":15,"y":25,"width":40,"height":4,
              "d":"M0 2 L40 2","fill":"none","stroke":"#123","stroke_width":6,
              "stroke_style":{"scaling":"fixed","cap":"square","dashes":[10,10],"dash_offset":0}}),
        json!({"op":"set","id":"dash","width":80,"height":20}),
        json!({"op":"transform","id":"dash","matrix":[1,0,0,0.5,0,0]}),
    ])
    .unwrap();
    let image = Image::render(&doc, 1);
    assert_eq!(image.alpha(13, 17), 255);
    assert_eq!(image.alpha(29, 17), 0);
    assert_eq!(image.alpha(33, 17), 255);
    assert_eq!(image.alpha(33, 22), 0);
    doc.edit(&[json!({"op":"fit_board","id":"main","target":"dash"})])
        .unwrap();
    let board = &doc.artboards()[0];
    assert!((board.x - 12.0).abs() < 1e-7, "{board:?}");
    assert!((board.width - 76.0).abs() < 1e-7, "{board:?}");
    assert!((board.height - 6.0).abs() < 1e-7, "{board:?}");
}

#[test]
fn native_mask_stroke_and_gradient_fill_render_independently() {
    let mut doc = Document::new(120, 80).unwrap();
    doc.edit(&[
        rectangle("mask",10.0,10.0,30.0,30.0),
        rectangle("content",15.0,0.0,40.0,80.0),
        json!({"op":"set","id":"content","gradient":{
            "kind":"linear","stops":[{"offset":0.0,"color":"#ff0000"},{"offset":1.0,"color":"#0000ff"}]
        }}),
        json!({"op":"group","id":"clipper","members":["content","mask"]}),
        json!({"op":"clip","id":"clipper","mask":"mask"}),
        stroke("mask",4,json!({"scaling":"fixed"})),
        json!({"op":"transform","id":"clipper","matrix":[2,0,0,0.5,6,14]}),
    ]).unwrap();
    let data = Image::render(&doc, 1);
    assert_eq!(data.alpha(24, 21), 255);
    assert_eq!(data.alpha(23, 21), 0);
    assert_eq!(data.alpha(34, 26), 0);
    assert_eq!(data.alpha(43, 26), 255);
    assert_ne!(data.pixel(43, 26), data.pixel(79, 26));
    assert_eq!(
        doc.svg()
            .unwrap()
            .matches("vector-effect=\"non-scaling-stroke\"")
            .count(),
        2
    );
}

#[test]
fn fixed_dash_guard_checks_group_transforms_and_sampled_motion() {
    let mut doc = Document::new(120, 80).unwrap();
    let setup = [
        rectangle("mark", 0.0, 0.0, 20.0, 20.0),
        stroke("mark", 4, json!({"scaling":"fixed","dashes":[1,1]})),
        rectangle("dummy", 0.0, 0.0, 1.0, 1.0),
        json!({"op":"group","id":"g","members":["mark","dummy"]}),
        json!({"op":"set_timeline","fps":12,"frames":2}),
    ];
    doc.edit(&setup).unwrap();
    let state = doc.inspect();
    let err = doc
        .edit(&[json!({"op":"transform","id":"g","matrix":[10000,0,0,1,0,0]})])
        .unwrap_err();
    assert!(err.contains("dash work"), "{err}");
    assert_eq!(doc.inspect(), state);
    doc.edit(&[json!({"op":"set_key","id":"mark","frame":1,"scale_x":10000})])
        .unwrap();
    assert!(doc.at_frame(1).unwrap_err().contains("dash work"));
}

#[test]
fn boolean_nonuniform_paint_keeps_fixed_style() {
    let mut doc = Document::new(100, 80).unwrap();
    let style = json!({"scaling":"fixed","cap":"round","dashes":[3.0,4.0],"dash_offset":1.0});
    doc.edit(&[
        rectangle("back", 0.0, 0.0, 24.0, 18.0),
        rectangle("front", 5.0, 3.0, 25.0, 23.0),
        stroke("front", 3, style.clone()),
        json!({"op":"transform","id":"front","matrix":[1.3,0,0,0.5,4,0]}),
        json!({"op":"boolean","mode":"union","id":"result","members":["back","front"]}),
    ])
    .unwrap();
    let state = doc.inspect();
    assert_eq!(state["layers"][0]["stroke_width"], 3.0);
    assert_eq!(state["layers"][0]["stroke_style"], style);
}

#[test]
fn uniform_stroke_uses_world_area_scale_for_width_dashes_and_fit() {
    let mut doc = Document::new(160, 90).unwrap();
    doc.edit(&[
        json!({"op":"create","kind":"path","id":"dash","x":15,"y":25,"width":40,"height":4,
            "d":"M0 2 L40 2","fill":"none","stroke":"#123","stroke_width":4,
            "stroke_style":{"scaling":"uniform","cap":"square","dashes":[5,5],"dash_offset":0}}),
        json!({"op":"set","id":"dash","width":160}),
        json!({"op":"transform","id":"dash","matrix":[-1,0,0,1,175,0]}),
    ])
    .unwrap();
    // The path's view scale is 4 × 1 and the reflection does not change its area.
    let data = Image::render(&doc, 1);
    assert_eq!(data.alpha(15, 27), 255);
    assert_eq!(data.alpha(24, 27), 0);
    assert_eq!(data.alpha(27, 23), 255);
    assert_eq!(data.alpha(27, 22), 0);
    let svg = doc.svg().unwrap();
    assert!(svg.contains("stroke-width=\"8\""));
    assert!(svg.contains("stroke-dasharray=\"10 10\""));
    assert!(svg.contains("data-liris-stroke-scale=\"2\""));
    assert_eq!(doc.inspect()["layers"][0]["stroke_width"], 4.0);

    doc.edit(&[json!({"op":"fit_board","id":"main","target":"dash"})])
        .unwrap();
    let board = &doc.artboards()[0];
    assert!((board.x - 6.0).abs() < 1e-7, "{board:?}");
    assert!((board.width - 158.0).abs() < 1e-7, "{board:?}");
    assert!((board.height - 8.0).abs() < 1e-7, "{board:?}");
}

#[test]
fn uniform_keep_area_stays_fixed_and_boolean_bakes_the_uniform_factor() {
    let mut doc = Document::new(160, 96).unwrap();
    doc.edit(&[
        rectangle("mark", 20.0, 15.0, 40.0, 40.0),
        stroke("mark", 4, json!({"scaling":"uniform"})),
        json!({"op":"set_timeline","fps":12,"frames":2}),
        json!({"op":"set_keep_area","id":"mark","enabled":true}),
        json!({"op":"set_key","id":"mark","frame":0,"scale_x":1}),
        json!({"op":"set_key","id":"mark","frame":1,"scale_x":4}),
    ])
    .unwrap();
    let data = Image::render(&doc.at_frame(1).unwrap(), 1);
    assert_eq!((0..96).filter(|&y| data.alpha(40, y) > 0).count(), 8);
    let mut doc = Document::new(160, 96).unwrap();
    doc.edit(&[
        rectangle("back", 0.0, 0.0, 25.0, 25.0),
        rectangle("front", 2.0, 2.0, 12.0, 12.0),
        stroke(
            "front",
            3,
            json!({"scaling":"uniform","dashes":[4.0,5.0],"dash_offset":-2.0}),
        ),
        json!({"op":"transform","id":"front","matrix":[4,0,0,1,0,0]}),
        json!({"op":"boolean","mode":"union","id":"result","members":["back","front"]}),
    ])
    .unwrap();
    let layer = &doc.inspect()["layers"][0];
    assert_eq!(layer["stroke_width"], 6.0);
    assert_eq!(
        layer["stroke_style"],
        json!({"scaling":"uniform","dashes":[8.0,10.0],"dash_offset":-4.0})
    );
}

#[test]
fn native_fixed_compensation_rejects_float32_singularity() {
    let mut doc = Document::new(80, 80).unwrap();
    doc.edit(&[
        rectangle("fixed", 5.0, 5.0, 10.0, 10.0),
        stroke("fixed", 2, json!({"scaling":"fixed"})),
        rectangle("dummy", 1.0, 1.0, 2.0, 2.0),
        json!({"op":"group","id":"almost","members":["fixed","dummy"]}),
        json!({"op":"transform","id":"almost","matrix":[1,1,1,1.000000001,0,0]}),
    ])
    .unwrap();
    assert!(doc.svg().is_ok());
    assert!(
        doc.render_png(None, 1, None)
            .unwrap_err()
            .contains("compensate")
    );
}
