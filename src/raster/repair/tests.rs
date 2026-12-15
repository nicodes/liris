use serde_json::{Value, json};

use super::*;

const WIDTH: usize = 96;
const HEIGHT: usize = 64;

fn surface(
    pattern: impl Fn(usize, usize) -> [u8; 4],
    damage: impl Fn(usize, usize) -> bool,
    blemish: [u8; 4],
) -> (Document, Vec<u8>) {
    let mut clean = Vec::new();
    let mut damaged = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let rgba = pattern(x, y);
            clean.extend_from_slice(&rgba);
            damaged.extend_from_slice(if damage(x, y) { &blemish } else { &rgba });
        }
    }
    let png = encode_image(WIDTH as u32, HEIGHT as u32, damaged)
        .unwrap()
        .png;
    (Document::from_png(&png, "image").unwrap(), clean)
}

fn read(doc: &Document) -> Vec<u8> {
    let digest = &doc.inspect()["layers"][0]["raster"]["asset"];
    decode_rgba(doc.asset_png(digest.as_str().unwrap()).unwrap(), true)
        .unwrap()
        .2
}

fn spot(x: usize, y: usize) -> bool {
    (x as f64 + 0.5 - 72.0).hypot(y as f64 + 0.5 - 32.0) < 4.0
}

fn repair() -> Value {
    json!({"op":"repair","id":"@selection","points":[[72,32]],"size":18})
}

fn gray(v: u8) -> [u8; 4] {
    [v, v, v, 255]
}

#[test]
fn repair_recovers_flat_ramps_edges_and_repeated_detail() {
    let cases: [fn(usize, usize) -> [u8; 4]; 6] = [
        |_, _| gray(160),
        |x, y| [80 + x as u8, 120 + y as u8, 80 + y as u8 + x as u8 / 2, 255],
        |x, _| gray(if x < 72 { 100 } else { 200 }),
        |x, y| gray(if x + y < 104 { 100 } else { 200 }),
        |_, y| gray(if y == 32 { 215 } else { 100 }),
        |x, y| {
            [
                50 + (x % 7) as u8 * 21,
                50 + (y % 5) as u8 * 29,
                50 + ((x + y) % 3) as u8 * 58,
                255,
            ]
        },
    ];
    for (i, pattern) in cases.into_iter().enumerate() {
        let (mut doc, clean) = surface(pattern, spot, gray(30));
        doc.edit(&[repair()]).unwrap();
        let data = read(&doc);
        let error = data
            .iter()
            .zip(clean)
            .map(|(&actual, expected)| actual.abs_diff(expected))
            .max()
            .unwrap();
        assert!(error <= 1, "case {i} maximum error {error}");
    }
}

#[test]
fn repair_respects_strength_alpha_and_original_without_storing_noops() {
    for (background, blemish, expected) in [
        (gray(160), gray(30), gray(95)),
        ([160, 160, 160, 255], [0, 0, 0, 0], [160, 160, 160, 128]),
    ] {
        let (mut doc, _) = surface(|_, _| background, spot, blemish);
        let before = read(&doc);
        let mut change = repair();
        change["flow"] = json!(0.5);
        doc.edit(&[change]).unwrap();
        let index = (32 * WIDTH + 72) * 4;
        assert_eq!(&read(&doc)[index..][..4], &expected);
        doc.edit(&[json!({"op":"adjust","id":"image","adjustment":{"kind":"reset"}})])
            .unwrap();
        assert_eq!(read(&doc), before);
    }
    for background in [gray(160), [0; 4]] {
        let mark = if background[3] == 0 {
            gray(30)
        } else {
            background
        };
        let (mut doc, _) = surface(|_, _| background, spot, mark);
        let state = doc.inspect();
        doc.edit(&[repair()]).unwrap();
        assert_eq!(state, doc.inspect());
    }
}

#[test]
fn repair_crosses_an_edge_during_a_drag_and_handles_the_image_corner() {
    let pattern = |x, _| gray(if x < 64 { 98 } else { 195 });
    let (mut doc, clean) = surface(
        pattern,
        |x, y| (35..82).contains(&x) && (30..34).contains(&y),
        gray(35),
    );
    let change =
        json!({"op":"repair","id":"image","points":[[36,32],[81,32]],"size":14,"spacing":0.15});
    doc.edit(&[change]).unwrap();
    assert_eq!(read(&doc), clean);

    let (mut doc, clean) = surface(|_, _| gray(168), |x, y| x < 5 && y < 5, gray(35));
    doc.edit(&[json!({"op":"repair","id":"image","points":[[3,3]],"size":18})])
        .unwrap();
    assert_eq!(read(&doc), clean);
}

#[test]
fn repair_rejects_invalid_and_unbounded_edits_atomically() {
    let (mut doc, _) = surface(|_, _| gray(160), spot, gray(30));
    let initial = doc.inspect();
    for invalid in [
        json!({"op":"repair","id":"image","points":[]}),
        json!({"op":"repair","id":"image","points":[[72,32]],"source":[21,5]}),
        json!({"op":"repair","id":"image","points":[[72,32]],"pressure":null}),
        json!({"op":"repair","id":"image","points":[[50,32]],"size":5000}),
    ] {
        assert!(doc.edit(&[repair(), invalid]).is_err());
        assert_eq!(doc.inspect(), initial);
    }
    doc.edit(&[json!({"op":"set","id":"image","locked":true})])
        .unwrap();
    assert!(doc.edit(&[repair()]).is_err());
    let mut batch = MAX_RASTER_EDIT_PIXELS - 3;
    let mut work = Work {
        used: 0,
        batch: &mut batch,
    };
    assert!(work.charge(4).is_err());
    assert_eq!(batch, MAX_RASTER_EDIT_PIXELS - 3);
}

#[test]
fn repair_preserves_an_axis_invariant_nonlinear_profile_and_large_flat_dabs() {
    for axis in [0, 1] {
        let (mut doc, clean) = surface(
            |x, y| {
                let p = [x, y][axis] as f64;
                gray((130.0 + 29.0 * (p * 0.17).sin()).round() as u8)
            },
            spot,
            gray(30),
        );
        doc.edit(&[repair()]).unwrap();
        assert_eq!(read(&doc), clean);
    }
    let mut doc = Document::new_photo(1024.0, 1024.0, "#a0a0a0", "image").unwrap();
    doc.edit(&[
        json!({"op":"paint","id":"image","points":[[516,507]],"size":63,"color":"#1e1e1e"}),
    ])
    .unwrap();
    doc.edit(&[json!({"op":"repair","id":"image","points":[[516,507]],"size":190})])
        .unwrap();
    let result = read(&doc);
    assert!(result.chunks_exact(4).all(|pixel| pixel == gray(160)));
}

#[test]
fn repair_source_over_accumulates_alpha_and_cannot_fill_a_wholly_masked_image() {
    let base = [125, 50, 165, 120];
    let (mut doc, _) = surface(|_, _| base, spot, [220, 180, 30, 160]);
    doc.edit(&[repair()]).unwrap();
    let rgba = read(&doc);
    let index = (32 * WIDTH + 72) * 4;
    assert_eq!(&rgba[index..][..4], &[164, 104, 109, 205]);
    let nearby = (32 * WIDTH + 66) * 4;
    assert_eq!(&rgba[nearby..][..4], &[125, 50, 165, 184]);

    let mut tiny = Document::new_photo(5.0, 5.0, "#a0a0a0", "image").unwrap();
    let before = tiny.inspect();
    assert!(
        tiny.edit(&[json!({"op":"repair","id":"image","points":[[2,2]],"size":30})])
            .unwrap_err()
            .contains("insufficient")
    );
    assert_eq!(tiny.inspect(), before);
}
