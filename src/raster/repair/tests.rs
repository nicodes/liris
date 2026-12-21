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
        json!({"op":"repair","id":"image","points":[[72,32]],"method":null}),
        json!({"op":"repair","id":"image","points":[[72,32]],"method":"unknown"}),
        json!({"op":"repair","id":"image","points":[[72,32]],"preserve_edges":true}),
        json!({"op":"repair","id":"image","points":[[72,32]],"method":"proximity","preserve_edges":true}),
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
fn repair_methods_preserve_default_and_produce_distinct_local_results() {
    let (doc, _) = surface(
        |x, y| gray(112 + ((x * 2377 + y * 1897 + x * y * 173) % 71) as u8),
        spot,
        gray(18),
    );
    let original = read(&doc);
    let run = |method: &str| {
        let mut result = doc.clone();
        let mut command = repair();
        if !method.is_empty() {
            command["method"] = json!(method);
        }
        result.edit(&[command]).unwrap();
        read(&result)
    };
    let content_aware = run("content-aware");
    assert_eq!(content_aware, run(""));
    let proximity = run("proximity");
    let texture = run("texture");
    assert_ne!(content_aware, proximity);
    assert_ne!(texture, proximity);
    assert_eq!(texture, run("texture"));
    for image in [&content_aware, &proximity, &texture] {
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let i = (y * WIDTH + x) * 4;
                if spot(x, y) {
                    assert!(
                        image[i] > 90,
                        "residual blemish at ({x}, {y}): {}",
                        image[i]
                    );
                } else if !(59..85).contains(&x) || !(19..45).contains(&y) {
                    assert_eq!(&image[i..i + 4], &original[i..i + 4]);
                }
            }
        }
    }
    let values = (29..35).flat_map(|y| (69..75).map(move |x| (y * WIDTH + x) * 4));
    let (lo, hi) = values.fold((u8::MAX, u8::MIN), |(lo, hi), i| {
        (lo.min(texture[i]), hi.max(texture[i]))
    });
    assert!(hi - lo >= 24, "texture lost contrast: {lo}–{hi}");
}

#[test]
fn alternative_repairs_respect_opacity_and_image_edges() {
    for method in ["proximity", "texture"] {
        let (mut doc, clean) = surface(|_, _| gray(168), |x, y| x < 5 && y < 5, gray(36));
        let mut change = json!({"op":"repair","id":"image","method":method,"points":[[3,3]],"size":18,"opacity":0.5});
        doc.edit(&[change.clone()]).unwrap();
        assert_eq!(&read(&doc)[..4], &gray(102), "{method}");
        doc.edit(&[json!({"op":"adjust","id":"image","adjustment":{"kind":"reset"}})])
            .unwrap();
        change["opacity"] = json!(1);
        doc.edit(&[change]).unwrap();
        assert_eq!(read(&doc), clean, "{method}");
        let (mut alpha, _) = surface(|_, _| [125, 50, 165, 120], spot, [220, 180, 30, 160]);
        let mut change = repair();
        change["method"] = json!(method);
        alpha.edit(&[change]).unwrap();
        let i = (32 * WIDTH + 72) * 4;
        assert_eq!(&read(&alpha)[i..i + 4], &[164, 104, 109, 205]);
        let mut tiny = Document::new_photo(5.0, 5.0, "#a0a0a0", "image").unwrap();
        let before = tiny.inspect();
        assert!(
            tiny.edit(&[
                json!({"op":"repair","id":"image","method":method,"points":[[2,2]],"size":30})
            ])
            .is_err()
        );
        assert_eq!(tiny.inspect(), before);
    }
}

#[test]
fn proximity_matches_a_single_dab_and_uses_shared_structure_for_a_drag() {
    let (doc, _) = surface(
        |x, _| gray(if x < 48 { 65 } else { 195 }),
        |x, y| (x as f64 + 0.5 - 48.0).hypot(y as f64 + 0.5 - 32.0) < 3.0,
        gray(18),
    );
    let mut stroke = json!({"op":"repair","id":"image","size":18,"points":[[48,32],[54,32]]});
    let mut shared = doc.clone();
    shared.edit(&[stroke.clone()]).unwrap();
    stroke["method"] = json!("proximity");
    let mut proximity = doc.clone();
    proximity.edit(&[stroke.clone()]).unwrap();
    assert_eq!(read(&proximity), read(&shared));
    stroke["spacing"] = json!(1);
    let mut spaced = doc;
    spaced.edit(&[stroke]).unwrap();
    let center = read(&spaced)[(32 * WIDTH + 48) * 4];
    assert!(
        (95..180).contains(&center),
        "single-dab edge value {center}"
    );
}

#[test]
fn all_repairs_preserve_repeating_detail_across_a_drag() {
    let (doc, clean) = surface(
        |x, y| gray(if (x / 3 + y / 3) % 2 == 0 { 85 } else { 195 }),
        |x, y| (36..62).contains(&x) && (30..34).contains(&y),
        gray(15),
    );
    for method in ["content-aware", "proximity", "texture"] {
        let mut fixed = doc.clone();
        fixed
            .edit(&[json!({
                "op":"repair","id":"image","method":method,"points":[[36,32],[62,32]],"size":12
            })])
            .unwrap();
        assert_eq!(read(&fixed), clean, "{method}");
    }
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

#[test]
fn structural_repair_keeps_two_tone_corners_with_a_clipped_stroke() {
    let corner = |x, y| {
        if x <= 26 && y >= 46 {
            [217, 182, 23, 255]
        } else {
            [38, 55, 159, 255]
        }
    };
    let damage = |x, y| (25..29).contains(&x) && (40..57).contains(&y);
    let (doc, clean) = surface(corner, damage, [214, 37, 102, 255]);
    for method in ["content-aware", "proximity"] {
        let mut result = doc.clone();
        result
            .edit(&[json!({
                "op":"repair", "id":"image", "method":method, "size":16,
                "points":[[27,40],[27,63]]
            })])
            .unwrap();
        assert_eq!(read(&result), clean, "{method}");
    }
}

#[test]
fn structural_repair_recovers_independent_curved_color_profiles() {
    let waves = |x: usize, y: usize| {
        let u = (x as f64 / 8.0).cos();
        let v = (y as f64 / 9.0).sin();
        [
            (117.0 + 30.0 * u + 28.0 * v).round() as u8,
            (126.0 + 39.0 * u - 19.0 * v).round() as u8,
            (133.0 - 22.0 * u + 42.0 * v).round() as u8,
            255,
        ]
    };
    let damage = |x, y| (37..61).contains(&x) && (21..26).contains(&y);
    let (doc, clean) = surface(waves, damage, [28, 190, 109, 255]);
    for method in ["content-aware", "proximity"] {
        let mut result = doc.clone();
        result
            .edit(&[json!({
                "op":"repair", "id":"image", "method":method, "size":16,
                "points":[[37,23.5],[62,23.5]]
            })])
            .unwrap();
        let actual = read(&result);
        assert!(
            actual
                .into_iter()
                .zip(&clean)
                .all(|(a, &b)| a.abs_diff(b) <= 2),
            "{method}"
        );
    }
}

#[test]
fn texture_preserve_edges_recovers_a_two_color_corner_without_changing_legacy_texture() {
    let corner = |x, y| {
        if x < 51 && y < 27 {
            [36, 81, 158, 255]
        } else {
            [211, 135, 42, 255]
        }
    };
    let damage = |x: usize, y: usize| (x as f64 + 0.5 - 51.0).hypot(y as f64 + 0.5 - 27.0) < 3.2;
    let (source, clean) = surface(corner, damage, [17, 24, 31, 255]);
    let run = |preserve_edges| {
        let mut doc = source.clone();
        let mut change = json!({
            "op":"repair","id":"image","method":"texture","points":[[51,27]],"size":18
        });
        if let Some(value) = preserve_edges {
            change["preserve_edges"] = json!(value);
        }
        doc.edit(&[change]).unwrap();
        read(&doc)
    };
    let original = run(None);
    assert_eq!(original, run(Some(false)));
    assert_ne!(original, clean);
    assert_eq!(run(Some(true)), clean);
}

#[test]
fn texture_preserve_edges_continues_noisy_repeating_stripes() {
    for vertical in [false, true] {
        let (mut doc, clean) = surface(
            |x, y| {
                let normal = if vertical { x } else { y };
                let tangent = if vertical { y } else { x };
                let stripe = [40, 92, 51, 79, 45, 61, 48][normal % 7];
                let pixel = (y * WIDTH + x) as u32;
                let mixed = pixel.wrapping_mul(0x9e37_79b9);
                let noise = ((mixed ^ (mixed >> 16)) % 13) as u8;
                gray(stripe + tangent as u8 / 4 + noise)
            },
            spot,
            gray(220),
        );
        let mut change = repair();
        change["method"] = json!("texture");
        change["preserve_edges"] = json!(true);
        doc.edit(&[change]).unwrap();
        let pixels = read(&doc);
        for (i, (actual, expected)) in pixels
            .chunks_exact(4)
            .zip(clean.chunks_exact(4))
            .enumerate()
        {
            let (x, y) = (i % WIDTH, i / WIDTH);
            let distance = (x as f64 + 0.5 - 72.0).hypot(y as f64 + 0.5 - 32.0);
            let tolerance = if distance < 10.0 { 13 } else { 0 };
            assert!(
                actual[0].abs_diff(expected[0]) <= tolerance,
                "pixel {x},{y}"
            );
        }
    }
}

#[test]
fn texture_preserve_edges_reconnects_two_oblique_corner_arms() {
    let center = [37.0, 36.0];
    let delta = |x: usize, y: usize| [x as f64 + 0.5 - 37.32, y as f64 + 0.5 - 35.82];
    let defect = |x, y| {
        let [dx, dy] = delta(x, y);
        dx.hypot(dy) < 3.5 || (dx - 2.3).hypot(dy + 1.5) < 1.25
    };
    let (mut doc, clean) = surface(
        |x, y| {
            let [dx, dy] = delta(x, y);
            let inside = [53.0_f64, 108.0].into_iter().all(|angle| {
                let (sin, cos) = angle.to_radians().sin_cos();
                dx * cos + dy * sin >= 0.0
            });
            let mixed = ((y * WIDTH + x) as u32).wrapping_mul(0x9e37_79b9);
            let grain = ((mixed ^ (mixed >> 16)) % 17) as i16 - 8;
            let [r, g, b] = if inside {
                [180, 152, 118]
            } else {
                [76, 92, 108]
            };
            [(r + grain) as u8, (g + grain) as u8, (b + grain) as u8, 255]
        },
        defect,
        [227, 219, 202, 255],
    );
    doc.edit(&[json!({
        "op":"repair", "id":"image", "points":[center], "size":22,
        "method":"texture", "preserve_edges":true
    })])
    .unwrap();
    let pixels = read(&doc);
    let mut error = 0;
    let mut count = 0;
    for (i, (pixel, expected)) in pixels
        .chunks_exact(4)
        .zip(clean.chunks_exact(4))
        .enumerate()
    {
        let (x, y) = (i % WIDTH, i / WIDTH);
        if defect(x, y) {
            error += pixel
                .iter()
                .zip(expected)
                .map(|(&a, &b)| usize::from(a.abs_diff(b)))
                .max()
                .unwrap();
            count += 1;
        }
        let [dx, dy] = delta(x, y);
        if dx.hypot(dy) > 16.0 {
            assert_eq!(pixel, expected);
        }
    }
    assert!(
        error <= count * 23,
        "average corner error {}",
        error as f64 / count as f64
    );
}

#[test]
fn texture_preserve_edges_uses_surviving_crossings_to_align_corner_gradients() {
    let center = [43.0, 40.0];
    let delta = |x: usize, y: usize| [x as f64 + 0.5 - 43.32, y as f64 + 0.5 - 39.82];
    let damage = |x, y| {
        let [dx, dy] = delta(x, y);
        dx.hypot(dy) < 3.5 || (dx - 2.3).hypot(dy + 1.5) < 1.25
    };
    let (mut doc, clean) = surface(
        |x, y| {
            let [dx, dy] = delta(x, y);
            let inside = [-58.0_f64, 24.0].into_iter().all(|angle| {
                let (sin, cos) = angle.to_radians().sin_cos();
                dx * cos + dy * sin >= 0.0
            });
            let mixed = ((y * WIDTH + x) as u32).wrapping_mul(0x9e37_79b9);
            let grain = ((mixed ^ (mixed >> 16)) % 17) as i16 - 8;
            let tone = if inside {
                [180, 152, 118]
            } else {
                [76, 92, 108]
            };
            let [r, g, b] = tone.map(|value| (value + grain) as u8);
            [r, g, b, 255]
        },
        damage,
        [227, 219, 202, 255],
    );
    doc.edit(&[json!({
        "op":"repair", "id":"image", "points":[center], "size":23,
        "method":"texture", "preserve_edges":true
    })])
    .unwrap();
    let pixels = read(&doc);
    let mut defect = 0;
    let mut gradient = 0;
    let mut count = 0;
    for i in 0..WIDTH * HEIGHT {
        let (x, y) = (i % WIDTH, i / WIDTH);
        let start = i * 4;
        if damage(x, y) {
            count += 1;
            defect += (0..3)
                .map(|c| usize::from(pixels[start + c].abs_diff(clean[start + c])))
                .max()
                .unwrap();
            for neighbor in [i - 1, i + 1, i - WIDTH, i + WIDTH] {
                let contrast = |image: &[u8], c| {
                    i16::from(image[start + c]) - i16::from(image[neighbor * 4 + c])
                };
                gradient += (0..3)
                    .map(|c| usize::from(contrast(&pixels, c).abs_diff(contrast(&clean, c))))
                    .max()
                    .unwrap();
            }
        }
        let [dx, dy] = delta(x, y);
        if dx.hypot(dy) > 14.0 {
            assert_eq!(&pixels[start..start + 4], &clean[start..start + 4]);
        }
    }
    assert!(defect <= count * 11);
    assert!(gradient <= count * 4 * 16);
}

#[test]
fn targeted_repair_keeps_alpha_and_unaffected_pixels_and_reports_source_bounds() {
    let (mut doc, _) = surface(
        |x, y| {
            if x == 4 && y == 31 {
                [93, 119, 160, 0]
            } else {
                [93, 119, 160, 181]
            }
        },
        |x, y| x < 4 && (28..34).contains(&y),
        [215, 169, 131, 162],
    );
    let original = read(&doc);
    let change = json!({
        "op":"repair","id":"@selection","method":"texture",
        "points":[[2.5,31.5]],"size":9,"context_padding":32
    });
    let (png, context, affected) = doc.preview_photo_repair_areas(change.clone()).unwrap();
    let (w, h, overlay) = decode_rgba(&png, true).unwrap();
    assert_eq!([w, h], [context[2] as u32, context[3] as u32]);
    assert_eq!(context[0], 0);
    assert_eq!(affected[0], 0);
    assert!(context[2] > affected[2]);
    assert!(overlay.chunks_exact(4).all(|pixel| pixel[3] == 255));
    assert_eq!(read(&doc), original);

    let mut fields = change.clone();
    fields.as_object_mut().unwrap().remove("op");
    let stroke: RepairStroke = serde_json::from_value(fields).unwrap();
    let mut work = 0;
    let mask = stroke
        .sample_mask([WIDTH, HEIGHT], &mut work)
        .unwrap()
        .unwrap();
    let check = Repair::new([WIDTH, HEIGHT], &original, &mask);
    doc.edit(&[change]).unwrap();
    let after = read(&doc);
    assert_ne!(after, original);
    for (index, (before, after)) in original
        .chunks_exact(4)
        .zip(after.chunks_exact(4))
        .enumerate()
    {
        assert_eq!(before[3], after[3]);
        if before[3] == 0 || check.coverage([(index % WIDTH) as i32, (index / WIDTH) as i32]) == 0.0
        {
            assert_eq!(before, after);
        }
    }
}

#[test]
fn targeted_repair_rejects_invalid_context_without_editing_and_handles_empty_support() {
    let (mut doc, _) = surface(|_, _| gray(120), spot, gray(220));
    let initial = read(&doc);
    let targeted = json!({
        "op":"repair","id":"image","method":"texture",
        "points":[[90,10]],"size":8,"context_padding":32
    });
    for (field, value) in [
        ("context_padding", json!(31)),
        ("context_padding", json!(65)),
        ("context_padding", json!(32.5)),
        ("context_padding", Value::Null),
        ("method", json!("proximity")),
    ] {
        let mut invalid = targeted.clone();
        invalid[field] = value;
        assert!(doc.preview_photo_repair_areas(invalid.clone()).is_err());
        assert!(doc.edit(&[invalid]).is_err());
        assert_eq!(read(&doc), initial);
    }
    let mut empty = targeted;
    empty["opacity"] = json!(0);
    assert!(doc.preview_photo_repair_areas(empty.clone()).is_err());
    doc.edit(&[empty]).unwrap();
    assert_eq!(read(&doc), initial);
}

#[test]
fn repair_protection_counts_union_with_exact_one_pixel_and_touching_edges() {
    let mask = HealMask {
        origin: [1, 1],
        width: 3,
        height: 2,
        cover: vec![1.0; 6],
        dab_count: 1,
    };
    let rects = [
        [0, 1, 1, 1],
        [1, 1, 1, 1],
        [1, 1, 2, 1],
        [2, 1, 1, 1],
        [3, 2, 1, 1],
    ];
    protect::validate(&rects, [4, 3]).unwrap();
    let footprint = protect::Footprint::measure(&rects, [4, 3], &mask, false).unwrap();
    assert_eq!(footprint.report.requested_pixels, 6);
    assert_eq!(footprint.report.protected_pixels, 3);
    assert_eq!(footprint.report.effective_pixels, 3);
    assert!(
        protect::validate(&[[3, 2, 2, 1]], [4, 3])
            .unwrap_err()
            .contains("inside")
    );
    assert!(
        protect::validate(&[[3, 3, 1, 1]], [4, 3])
            .unwrap_err()
            .contains("inside")
    );
    assert!(
        protect::validate(&[[4, 2, 0, 1]], [4, 3])
            .unwrap_err()
            .contains("positive")
    );
    assert!(protect::validate(&[[u32::MAX, 0, 2, 1]], [4, 3]).is_err());
}

#[test]
fn protected_repair_keeps_exact_rgba_and_leaves_the_unprotected_candidate_unchanged() {
    let (mut protected, _) = surface(
        |x, y| {
            if (30..32).contains(&x) && (30..34).contains(&y) {
                [230, 198, 70, 193]
            } else {
                [75, 105, 126, 221]
            }
        },
        |x, y| (33..36).contains(&x) && (30..34).contains(&y),
        [240, 40, 31, 185],
    );
    let original = read(&protected);
    let ordinary = json!({"op":"repair","id":"image","points":[[32.5,31.5]],"size":16,
        "method":"texture","context_padding":32});
    let mut unprotected = protected.clone();
    unprotected.edit(std::slice::from_ref(&ordinary)).unwrap();
    let full = read(&unprotected);
    let mut guarded = ordinary.clone();
    guarded["protected_rects"] = json!([[30, 30, 2, 4], [31, 30, 1, 3]]);
    let preview = protected
        .preview_photo_repair_details(guarded.clone())
        .unwrap();
    assert_eq!(preview.protection.unwrap().protected_pixels, 8);
    let mut entire = guarded.clone();
    entire["protected_rects"] = json!([[0, 0, WIDTH, HEIGHT]]);
    assert!(
        protected
            .preview_photo_repair_details(entire.clone())
            .err()
            .unwrap()
            .contains("entire repair footprint")
    );
    assert!(
        protected
            .edit(&[entire])
            .unwrap_err()
            .contains("entire repair footprint")
    );
    assert_eq!(read(&protected), original);
    protected.edit(&[guarded]).unwrap();
    let after = read(&protected);
    let index = |x, y| (y * WIDTH + x) * 4;
    let mut improved = false;
    for i in (0..original.len()).step_by(4) {
        let p = i / 4;
        let (x, y) = (p % WIDTH, p / WIDTH);
        let expected = if (30..32).contains(&x) && (30..34).contains(&y) {
            &original
        } else {
            &full
        };
        assert_eq!(&after[i..i + 4], &expected[i..i + 4]);
        if (33..36).contains(&x) && (30..34).contains(&y) {
            improved |= after[i] != original[i];
        }
    }
    assert!(improved);
    let corner = index(30, 30);
    assert_eq!(&after[corner..corner + 4], &original[corner..corner + 4]);
}

#[test]
fn guided_corner_restores_an_opaque_wedge_and_preserves_protected_pixels() {
    let (mut document, clean) = surface(
        |x, y| {
            if x >= 38 && y >= 36 {
                [217, 169, 89, 255]
            } else {
                [53, 86, 138, 255]
            }
        },
        |x, y| (36..40).contains(&x) && (34..39).contains(&y),
        [230, 102, 140, 255],
    );
    let original = read(&document);
    let change = json!({
        "op":"repair","id":"image","method":"guided-corner","points":[[38.0,36.0]],
        "edge_points":[[38.0,36.0],[56.0,36.0],[38.0,55.0]],
        "size":14,"hardness":1.0,"opacity":1.0,"flow":1.0,
        "protected_rects":[[37,35,1,1]]
    });
    let details = document
        .preview_photo_repair_details(change.clone())
        .unwrap();
    assert_eq!(details.protection.unwrap().protected_pixels, 1);
    assert_eq!(read(&document), original);
    document.edit(std::slice::from_ref(&change)).unwrap();
    let mut expected = clean;
    let i = (35 * WIDTH + 37) * 4;
    expected[i..i + 4].copy_from_slice(&original[i..i + 4]);
    assert_eq!(read(&document), expected);
    let mut reverse = change.clone();
    reverse["edge_points"] = json!([[38.0, 36.0], [38.0, 55.0], [56.0, 36.0]]);
    document.edit(&[reverse]).unwrap();
    assert_eq!(read(&document), expected);
    document
        .edit(&[json!({"op":"set","id":"image","locked":true})])
        .unwrap();
    assert!(document.edit(&[change]).unwrap_err().contains("locked"));
    assert_eq!(read(&document), expected);
}

#[test]
fn guided_corner_refuses_weak_support_and_misplaced_guides_atomically() {
    let (mut document, _) = surface(
        |x, y| gray(if x >= 38 && y >= 36 { 110 } else { 98 }),
        |x, y| (36..40).contains(&x) && (34..39).contains(&y),
        gray(185),
    );
    let original = read(&document);
    let change = json!({
        "op":"repair","id":"image","method":"guided-corner","points":[[38.0,36.0]],
        "edge_points":[[38.0,36.0],[56.0,36.0],[38.0,55.0]],"size":14
    });
    assert!(
        document
            .edit(std::slice::from_ref(&change))
            .unwrap_err()
            .contains("contrast")
    );
    let mut bad = change;
    bad["edge_points"] = json!([[38.0, 36.0], [56.0, 36.0], [22.0, 36.0]]);
    assert!(document.edit(&[bad]).unwrap_err().contains("35–145"));
    assert_eq!(read(&document), original);
}

#[test]
fn corner_suggestion_requires_surrounding_consensus_and_is_read_only() {
    let (mut document, clean) = surface(
        |x, y| {
            if x >= 38 && y >= 32 {
                [217, 169, 89, 255]
            } else {
                [53, 86, 138, 255]
            }
        },
        |x, y| (36..40).contains(&x) && (30..35).contains(&y),
        [230, 102, 140, 255],
    );
    let original = read(&document);
    let change = json!({"op":"suggest_photo_corner","id":"image","points":[[38.2,32.3]],
        "size":14,"protected_rects":[[37,31,1,1]]});
    // The outer support ring would extend past the bottom of this image.
    // Such a dab must decline without proposing any destructive edit.
    let mut near_edge = change.clone();
    near_edge["points"] = json!([[38.2, 36.3]]);
    let refused = document.preview_edit(near_edge).unwrap();
    assert_eq!(refused["status"], "declined");
    assert!(refused.get("change").is_none());
    assert_eq!(read(&document), original);
    let report = document.preview_edit(change.clone()).unwrap();
    assert_eq!(report["status"], "suggested");
    let point = &report["evidence"]["points"][0];
    assert!((point[0].as_f64().unwrap() - 38.0).abs() < 0.7);
    assert!((point[1].as_f64().unwrap() - 32.0).abs() < 0.7);
    assert_eq!(read(&document), original);
    assert!(document.edit(std::slice::from_ref(&change)).is_err());
    document.edit(&[report["change"].clone()]).unwrap();
    let after = read(&document);
    let protected = (31 * WIDTH + 37) * 4;
    assert_eq!(
        &after[protected..protected + 4],
        &original[protected..protected + 4]
    );
    let errors = |image: &[u8]| {
        image
            .iter()
            .zip(&clean)
            .map(|(&a, &b)| usize::from(a.abs_diff(b)))
            .sum::<usize>()
    };
    assert!(errors(&after) * 5 < errors(&original));
    let (flat, _) = surface(|_, _| gray(95), |x, y| x == 38 && y == 32, gray(180));
    let rejected = flat.preview_edit(change).unwrap();
    assert_eq!(rejected["status"], "declined");
    assert!(rejected.get("change").is_none());
}
