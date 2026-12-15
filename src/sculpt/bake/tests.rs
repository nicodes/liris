use std::io::Cursor;

use serde_json::json;

use super::*;

const FLOOR: &str = concat!(
    "v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\n",
    "vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\n",
    "usemtl Floor\nf 1/1/1 2/2/1 3/3/1 4/4/1\n",
);
const WALL: &str = concat!(
    "v 1 -1 1\nv -1 -1 1\n",
    "vt 1 0\nvt 2 0\nvt 2 1\nvt 1 1\nvn 0 -1 0\n",
    "usemtl Wall\nf 1/5/2 2/6/2 5/7/2 6/8/2\n",
);

fn options(map: SculptBakeMap) -> SculptBakeOptions {
    SculptBakeOptions {
        material: "Floor".into(),
        map,
        size: 32,
        ..Default::default()
    }
}

fn decode(data: &[u8], expected: png::ColorType, size: u32) -> Vec<u16> {
    let mut reader = png::Decoder::new(Cursor::new(data)).read_info().unwrap();
    assert_eq!(reader.info().color_type, expected);
    assert!(reader.info().srgb.is_none());
    assert!(reader.info().gama_chunk.is_none());
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let output = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(output.bit_depth, png::BitDepth::Sixteen);
    assert_eq!((output.width, output.height), (size, size));
    pixels
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect()
}

#[test]
fn flat_normals_are_exact_and_world_normals_follow_mesh_rotation() {
    let mut doc = Document::from_obj(FLOOR.as_bytes()).unwrap();
    let tangent = options(SculptBakeMap::Normal);
    let world = options(SculptBakeMap::WorldNormal);
    let bake = |doc: &Document, options: &SculptBakeOptions| {
        decode(
            &doc.bake_mesh_png(options).unwrap(),
            png::ColorType::Rgb,
            options.size,
        )
    };
    assert_eq!(bake(&doc, &tangent), [32768, 32768, 65535].repeat(32 * 32));
    assert_eq!(bake(&doc, &world), [32768, 32768, 65535].repeat(32 * 32));
    doc.edit(&[json!({"op":"set_mesh","rotate_y":90.0})])
        .unwrap();
    assert_eq!(bake(&doc, &world), [65535, 32768, 32768].repeat(32 * 32));
    assert_eq!(bake(&doc, &tangent), [32768, 32768, 65535].repeat(32 * 32));

    let tilted = FLOOR.replace("vn 0 0 1", "vn 0.6 0 0.8");
    let smooth = Document::from_obj(tilted.as_bytes()).unwrap();
    assert!(
        bake(&smooth, &tangent)
            .chunks_exact(3)
            .all(|p| { p[0] == 13107 && p[1] == 32768 && p[2].abs_diff(58982) <= 1 })
    );
}

#[test]
fn ao_attenuates_with_distance_and_includes_backfaces_on_other_tiles() {
    let floor = Document::from_obj(FLOOR.as_bytes()).unwrap();
    let corner = Document::from_obj(format!("{FLOOR}{WALL}").as_bytes()).unwrap();
    let reverse_wall = WALL.replace("1/5/2 2/6/2 5/7/2 6/8/2", "6/8/2 5/7/2 2/6/2 1/5/2");
    let reversed = Document::from_obj(format!("{FLOOR}{reverse_wall}").as_bytes()).unwrap();
    let options = options(SculptBakeMap::AmbientOcclusion);
    let bake = |doc: &Document, options: &SculptBakeOptions| {
        decode(
            &doc.bake_mesh_png(options).unwrap(),
            png::ColorType::Grayscale,
            options.size,
        )
    };
    assert_eq!(bake(&floor, &options), vec![65535; 32 * 32]);
    let samples = bake(&corner, &options);
    assert_eq!(samples, bake(&corner, &options));
    assert_eq!(samples, bake(&reversed, &options));
    assert!(samples[31 * 32 + 16] < 42000);
    assert!(samples[16] > 65000);
    let short = bake(
        &corner,
        &SculptBakeOptions {
            distance: 0.01,
            ..options
        },
    );
    assert_eq!(short, vec![65535; 32 * 32]);
}

#[test]
fn clips_tile_coverage_and_retains_first_triangle_when_uvs_overlap() {
    let left = FLOOR
        .replace("vt 1 0", "vt 0.5 0")
        .replace("vt 1 1", "vt 0.5 1");
    let copy = concat!(
        "v -1 -1 2\nv 1 -1 2\nv 1 1 2\nv -1 1 2\n",
        "vn 0 1 0\nf 5/1/2 6/2/2 7/3/2 8/4/2\n"
    );
    let left_without_normal = left.replace("vn 0 0 1", "vn 0.6 0 0.8");
    let overlap = Document::from_obj(format!("{left_without_normal}{copy}").as_bytes()).unwrap();
    let opt = options(SculptBakeMap::WorldNormal);
    let values = decode(
        &overlap.bake_mesh_png(&opt).unwrap(),
        png::ColorType::Rgb,
        opt.size,
    );
    assert_eq!(&values[..3], &[52428, 32768, 58982]);
    assert_eq!(&values[16 * 3..17 * 3], &[32768, 32768, 65535]);
    let crossing = FLOOR
        .replace("vt 1 0", "vt 1.5 0")
        .replace("vt 1 1", "vt 1.5 1");
    let spanning = Document::from_obj(crossing.as_bytes()).unwrap();
    assert!(
        spanning
            .bake_mesh_png(&SculptBakeOptions {
                tile: 1002,
                ..opt.clone()
            })
            .is_ok()
    );
    assert!(
        spanning
            .bake_mesh_png(&SculptBakeOptions { tile: 1003, ..opt })
            .unwrap_err()
            .contains("no covered")
    );
}

#[test]
fn rejects_bad_options_missing_material_excessive_rays_and_cancellation() {
    let floor = Document::from_obj(FLOOR.as_bytes()).unwrap();
    let opt = options(SculptBakeMap::AmbientOcclusion);
    assert!(SculptBakeMap::parse("ao").is_err());
    for invalid in [
        SculptBakeOptions {
            size: 15,
            ..opt.clone()
        },
        SculptBakeOptions {
            rays: 0,
            ..opt.clone()
        },
        SculptBakeOptions {
            distance: f64::NAN,
            ..opt.clone()
        },
        SculptBakeOptions {
            tile: 1000,
            ..opt.clone()
        },
    ] {
        assert!(invalid.validate().is_err());
    }
    assert!(
        floor
            .bake_mesh_png(&SculptBakeOptions {
                material: "Other".into(),
                ..opt.clone()
            })
            .unwrap_err()
            .contains("unknown")
    );
    assert!(
        floor
            .bake_mesh_png(&SculptBakeOptions {
                size: 1024,
                ..opt.clone()
            })
            .unwrap_err()
            .contains("ray budget")
    );
    let mut calls = 0;
    let result = floor.bake_mesh_png_cancellable(&opt, || {
        calls += 1;
        calls > 3
    });
    assert!(result.unwrap_err().contains("cancelled"));
}
