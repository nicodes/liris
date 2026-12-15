use serde_json::json;

use super::*;
use crate::{
    EditBatch, ProjectEdit, ProjectFile, SculptBakeMap, SculptBakeOptions, SculptRenderOptions,
};

const NORMAL: SculptMeshMap = SculptMeshMap::Normal;
const AO: SculptMeshMap = SculptMeshMap::AmbientOcclusion;
const MODEL: &[u8] = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nusemtl Panel\nf 1/1/1 2/2/1 3/3/1 4/4/1\n";

fn png(
    map: SculptMeshMap,
    width: u32,
    height: u32,
    depth: png::BitDepth,
    values: &[u8],
    srgb: bool,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(map.color());
    encoder.set_depth(depth);
    if srgb {
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(values).unwrap();
    writer.finish().unwrap();
    bytes
}

fn png16(map: SculptMeshMap, values: &[u16]) -> Vec<u8> {
    let width = (values.len() / if map == NORMAL { 3 } else { 1 }) as u32;
    let bytes: Vec<_> = values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    png(map, width, 1, png::BitDepth::Sixteen, &bytes, false)
}

fn set(doc: &mut Document, map: SculptMeshMap, values: &[u16]) {
    doc.apply_mesh_map(MeshMapPlacement::new(&png16(map, values), "Panel", 1001, map).unwrap())
        .unwrap();
}

fn remove(map: SculptMeshMap) -> serde_json::Value {
    json!({"op":"remove_mesh_map","material":"Panel","tile":1001,"map":map.as_str()})
}

#[test]
fn maps_preserve_precision_and_snapshots_after_replace_remove_and_reload() {
    let normal = png16(NORMAL, &[0x0102, 0xabcd, 0xeff2, 17, 3, 32768]);
    let initial = Document::from_obj(MODEL).unwrap();
    let path = std::env::temp_dir().join(format!(
        "liris-test-map-history-{}.json",
        std::process::id()
    ));
    let file = ProjectFile::new(&path);
    file.create(initial).unwrap();
    let edit = |bytes, map| ProjectEdit::set_mesh_map(bytes, "Panel", 1001, map).unwrap();
    let first = file.update(Some(0), edit(&normal, NORMAL)).unwrap();
    let stored = first.document.mesh_map_png("Panel", 1001, NORMAL).unwrap();
    assert_eq!(
        read_png(&normal, NORMAL).unwrap(),
        read_png(&stored, NORMAL).unwrap()
    );
    assert!(first.document.texture_png("Panel", 1001).is_err());
    let ao8 = png(AO, 2, 1, png::BitDepth::Eight, &[73, 193], false);
    let second = file.update(Some(1), edit(&ao8, AO)).unwrap();
    assert_eq!(
        read_png(
            &second.document.mesh_map_png("Panel", 1001, AO).unwrap(),
            AO
        )
        .unwrap()
        .2,
        [73 * 257, 193 * 257]
    );
    let old_high = second
        .document
        .sculpt
        .as_ref()
        .unwrap()
        .mesh_maps
        .iter()
        .find(|slot| slot.map == NORMAL)
        .unwrap()
        .asset
        .clone();
    let replacement = png16(NORMAL, &[65535, 32648, 46789]);
    let replaced = file.update(Some(2), edit(&replacement, NORMAL)).unwrap();
    assert!(replaced.document.asset_png(&old_high).is_none());
    let remove = ProjectEdit::Batch(EditBatch::try_from(vec![remove(NORMAL)]).unwrap());
    let removed = file.update(Some(3), remove).unwrap();
    assert!(
        removed
            .document
            .mesh_map_png("Panel", 1001, NORMAL)
            .is_err()
    );
    let undo = file.update(Some(4), ProjectEdit::Undo).unwrap();
    assert_eq!(
        read_png(
            &undo.document.mesh_map_png("Panel", 1001, NORMAL).unwrap(),
            NORMAL
        )
        .unwrap()
        .2,
        [65535, 32648, 46789]
    );
    let undo_again = file.update(Some(5), ProjectEdit::Undo).unwrap();
    assert_eq!(
        undo_again
            .document
            .mesh_map_png("Panel", 1001, NORMAL)
            .unwrap(),
        stored
    );
    let redo = file.update(Some(6), ProjectEdit::Redo).unwrap();
    assert_eq!(
        redo.document.inspect()["sculpt"]["mesh_maps"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(file.update(Some(2), edit(&normal, NORMAL)).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn rejects_profile_wrong_channels_bad_dimensions_and_tampered_data() {
    let mut doc = Document::from_obj(MODEL).unwrap();
    assert!(
        MeshMapPlacement::new(
            &png(AO, 1, 1, png::BitDepth::Eight, &[255], true),
            "Panel",
            1001,
            AO
        )
        .is_err()
    );
    assert!(MeshMapPlacement::new(&png16(AO, &[234]), "Panel", 1001, NORMAL).is_err());
    assert!(MeshMapPlacement::new(&png16(AO, &[100; 1025]), "Panel", 1001, AO).is_err());
    let absent = MeshMapPlacement::new(&png16(AO, &[234]), "Panel", 1002, AO).unwrap();
    assert!(doc.apply_mesh_map(absent).is_err());
    let mut corrupt = png16(AO, &[8765]);
    corrupt.pop();
    assert!(MeshMapPlacement::new(&corrupt, "Panel", 1001, AO).is_err());
    set(&mut doc, NORMAL, &[32768, 32768, 65535]);
    let value = serde_json::to_value(&doc).unwrap();
    for (key, replacement) in [
        ("width", json!(2)),
        ("low_asset", json!(null)),
        ("tile", json!(1002)),
    ] {
        let mut bad = value.clone();
        bad["sculpt"]["mesh_maps"][0][key] = replacement;
        assert!(serde_json::from_value::<Document>(bad).is_err());
    }
    let mut bad = value.clone();
    bad["sculpt"]["mesh_maps"] = json!(vec![value["sculpt"]["mesh_maps"][0].clone(); 2]);
    assert!(serde_json::from_value::<Document>(bad).is_err());
}

#[test]
fn neutral_bakes_preserve_material_and_only_material_uses_assigned_maps() {
    let mut doc = Document::from_obj(MODEL).unwrap();
    let opts = |view: &str| SculptRenderOptions {
        view: view.into(),
        width: 93,
        height: 87,
        yaw: 0.0,
        pitch: 0.0,
        ..Default::default()
    };
    let render = |d: &Document, view| d.render_mesh_png(&opts(view)).unwrap();
    let baseline = doc.clone();
    let material = render(&doc, "material");
    for (kind, bake_kind) in [
        (NORMAL, SculptBakeMap::Normal),
        (AO, SculptBakeMap::AmbientOcclusion),
    ] {
        let baked = doc
            .bake_mesh_png(&SculptBakeOptions {
                material: "Panel".into(),
                map: bake_kind,
                size: 16,
                ..Default::default()
            })
            .unwrap();
        doc.apply_mesh_map(MeshMapPlacement::new(&baked, "Panel", 1001, kind).unwrap())
            .unwrap();
        assert_eq!(material, render(&doc, "material"));
    }
    set(&mut doc, NORMAL, &[32768; 3]);
    assert_eq!(material, render(&doc, "material"));
    set(
        &mut doc,
        NORMAL,
        &[65535, 32768, 32768, 32768, 32768, 65535],
    );
    assert_ne!(material, render(&doc, "material"));
    doc.edit(&[remove(NORMAL)]).unwrap();
    set(&mut doc, AO, &[0, 65535]);
    assert_ne!(material, render(&doc, "material"));
    for view in ["shaded", "color", "wire", "uv", "roughness", "metallic"] {
        assert_eq!(render(&doc, view), render(&baseline, view));
    }

    doc.edit(&[
        json!({"op":"create_texture","material":"Panel","tile":1001,"width":1,"height":1}),
        json!({"op":"remove_texture","material":"Panel","tile":1001}),
        json!({"op":"set_mesh","rotate_z":90}),
    ])
    .unwrap();
    assert!(doc.mesh_map_png("Panel", 1001, AO).is_ok());
    let asset = doc.sculpt.as_ref().unwrap().mesh_maps[0].asset.clone();
    doc.edit(&[json!({"op":"remove_mesh"})]).unwrap();
    assert!(doc.asset_png(&asset).is_none());
}

#[test]
fn mirrored_uvs_and_back_faces_keep_the_authored_tangent_orientation() {
    use crate::sculpt::bake::TangentFrame;
    let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let plain = TangentFrame::new(points, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]).unwrap();
    let mirrored = TangentFrame::new(points, [[1.0, 0.0], [0.0, 0.0], [1.0, 1.0]]).unwrap();
    for front in [-1.0, 1.0] {
        let normal = [0.0, 0.0, front];
        assert_eq!(plain.perturb(normal, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        assert_eq!(mirrored.perturb(normal, [1.0, 0.0, 0.0]), [-1.0, 0.0, 0.0]);
        assert_eq!(mirrored.perturb(normal, [0.0, 1.0, 0.0]), [0.0, 1.0, 0.0]);
        assert_eq!(mirrored.perturb(normal, [0.0, 0.0, 0.0]), normal);
    }
}
